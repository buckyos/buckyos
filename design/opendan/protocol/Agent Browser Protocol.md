# Agent Browser Protocol

Agent Service（opendan）的浏览器模块对外的接口：kRPC `browser.*`、屏幕 WebSocket、本机文件上传、`agent-browser` 的入口、网址规则、「Agent 浏览器」App 的外壳和它写给 Agent 的消息（Spider 库另见 [Spider Library Protocol](<Personal Site Protocol.md>)）。设计依据见 [Agent 浏览器实施 TODO](<../../../notepads/agent-runtime-browser-todo.md>) §5、[Agent 浏览器产品调整](<../../../notepads/agent-browser-product-upgrade-todo.md>) §3。

消费方：Desktop 的「Agent 浏览器」App（`src/frame/desktop/src/app/agent-browser/`）、`agent-browser` 命令（`publish/exttool/ext-core/browser/`）、`site` 命令的网址规则（`src/tools/buckyos-agent/lib/reflow.ts`）。

## 1. 名词

| 名词 | 含义 |
| --- | --- |
| 组（group） | 浏览器的标签页。每个 Agent 只有一个组，`group_id` 固定为 `default`：Agent 的每个会话操作的都是它，用户在「Agent 浏览器」里看的、操作的也是它。字段和参数里的 `group_id` 保留，取值只会是 `default` |
| 浏览器会话 | owner 和这个 Agent 的一个 MessageHub 会话：用户在「Agent 浏览器」里和 Agent 说话的地方，和浏览器有关的话都在这里说（交接、交办的任务、加入源站这些请求）。用 `browser.bind_default` 绑定，它的 id 是 `default_session_id`。写给会话的记录（§2.4）投给它，它的 UI Session 带 `browser` 手册 |
| 标签页（tab） | `tab_id` 是 CDP 的 target id |
| 操作方（controller） | `user` 或 `agent`。Agent 持有有效租约、用户又没有接手时是 `agent`，其他时候是 `user` |
| 租约（lease） | Agent 操作浏览器的凭据，默认 60 秒，靠 `browser.renew` 续。可以同时有几个租约（一个 UI Session 和它的 Work 会话、或几个会话各跑一条命令），只要有一个有效，操作方就是 `agent` |
| 接手（user_hold） | 用户明确接手，或 Agent 请用户接手之后，直到用户交还。期间 `browser.acquire` 失败 |

服务端把会话换成组：哪个 `session_id` 都是 `default`（登记表里没有的也是）。

浏览器会话怎么来：MessageHub 里和 Agent 的会话都是具名会话（id 是 msg-center 生成的），没有稳定的“默认会话”，所以由 App 建一个、绑定上。App 第一次要用到它时（打开对话框、交办任务、让 Agent 继续时带话、检查登录）在这个 Agent 名下带来源标记（owner 自己的会话 UI 状态里键 `ui.source`，值 `agent-browser`）的会话里找：已绑定的那个还在、也带标记就用它，否则取带标记的里最近活跃的，都没有就新建一个（标题“浏览器”，带标记；有会话的标记读不出来时不新建，报失败让用户重试）；`default_session_id` 不是它时调 `browser.bind_default`。没绑定之前浏览照常，只是没有会话收记录。

浏览器会话的 UI Session：服务端建 UI Session 时，它对应的 MessageHub 会话（`channels.outbound.to_session`）就是 `default_session_id` 的话，手册在模板的默认集合之外加上 `browser`（记在会话配置的 `extensions.opendan.cmd_skills`，提示词重新冻结时也带上）；Agent 没有这本手册、手册关着、或运行时达不到它的基线时，照常在冻结时去掉。别的会话不加。绑定改到一个已经有 UI Session、而它的手册里没有 `browser` 的会话时，服务端把那个 UI Session 归档（同 `/new`），这个会话的下一条消息开出的 UI Session 就有了；它正在跑一个 Turn 或有没结束的 Work 时不归档，等它以后开新的 UI Session。

反过来，浏览器会话的 UI Session 是：回复去向是 owner、`to_session` 等于 `default_session_id`、还没结束的 UI Session 里最新的一个。UI Session 在第一条消息到达时才创建，所以绑定了也可以还没有。

`group_id` 以 `_` 开头的组留给服务端自己用（后台任务（§7.1）开的标签页这一类，它的组是 `_job`）：不出现在 `browser.status` 里，不落盘，不计入 `max_tabs`，`take_over`、`hand_back`、`hand_to_agent` 引用它回 `no_such_group`。

新出现的标签页归哪个组，按顺序：有 opener 的归 opener 的组；服务端正在为某个组开标签页时归那个组；其他都归 `default`。

每个标签页单独一个窗口（`Target.createTarget {newWindow: true}`）：同一个窗口里排在后面的标签页不渲染，截屏流和 Playwright 的点击、截图都会停住。`agent-browser` 自己开标签页也要用 `newWindow: true`。无头浏览器（§6 的 `display`）的标签页服务端另开着焦点模拟（`Emulation.setFocusEmulationEnabled`）；有显示器的浏览器（`virtual`）不开，焦点就是显示器上的焦点。

浏览器有两种跑法（§6 `[loader.browser] display`）：

- `virtual`（Linux 的默认）：有窗口地跑在这个 Agent 自己的虚拟显示器上（TigerVNC 的 `Xvnc`），和桌面上的浏览器一样：身份（UA、UA-CH）、权限提示、下拉框、JS 弹框、账号选择这些都是浏览器自己的，画在显示器上。屏幕看到的是整块显示器，用户的操作是显示器上的鼠标和键盘（§3.6）。服务端不改浏览器的身份，不往页面里注入改变页面行为的脚本，不替用户拒绝权限。
- `headless`（其他平台的默认，或明确配置）：无头，屏幕是当前标签页的截屏流，输入走 DevTools；标签页的尺寸是看它的连接的视口，下拉框和 JS 弹框由服务端拦下交给 App（§3）。网站看到的身份是这个浏览器自己的：UA 里的 `HeadlessChrome` 换成 `Chrome`，UA-CH 是浏览器自己报的那份，不模拟手机；权限请求由浏览器自己处理（无头时没人看得到提示，一律被拒）；页面要通行密钥（passkey）时立刻失败（§6）。

## 2. kRPC

挂在 `/kapi/<agent_id>`，和 Agent Service 的其他方法一样。

### 2.1 共用的结构

```jsonc
// Tab
{ "tab_id": "E3F1…", "url": "https://example.com/", "title": "Example", "loading": false, "active": true }

// Group
{
  "group_id": "default",
  "controller": "user",            // user | agent
  "user_hold": false,
  "agent_state": "idle",           // idle | working | waiting_answer | waiting_takeover | done | stuck
  "note": null,                    // request_handover 带的说明；没有接手请求时是最近一次 release 带的
  "handover": null,                // { "reason": "password|captcha|other", "note": "...", "at_ms": 0 }
  "lease": null,                   // { "session_id": "...", "expires_at_ms": 0 }；有几个租约时是最晚到期的那个
  "tabs": [ /* Tab */ ]            // 浏览器没在运行时为空：存下来的标签页在下次启动时重开，那时才有 tab_id
}

// Status
{
  "enabled": true,                 // [loader.browser].enabled
  "available": true,               // 这个节点上有浏览器可以启动：ext-core 装了，浏览器也下载好了。不看 enabled
  "running": false,
  "unavailable": null,             // 不可用时的一句说明（英文，给人和 Agent 看）；可用但最近一次启动失败时是失败的原因
  "unavailable_code": null,        // 不可用的原因：disabled | no_package | not_downloaded | no_display；其他时候为 null
  "display": "virtual",            // 浏览器怎么跑：virtual（有窗口，在虚拟显示器上）| headless（§1、§6）
  "device_scale_factor": 2,        // virtual 时显示器的设备像素比（§6）；headless 时为 null
  "version": { "browser": "159.0.8154.6", "playwright": "1.65.1" },   // disabled、no_package 时为 null
  "download": null,                // not_downloaded 时浏览器这个在线项的下载情况：{package, item, state: missing|downloading|failed, downloaded_bytes, size_bytes, error}；其他时候没有这个字段
  "default_session_id": null,      // 浏览器会话（browser.bind_default 绑定的 MessageHub 会话），没绑定时为 null
  "groups": [ /* Group */ ]        // 总是只有一个：default
}
```

`unavailable_code` 是稳定的取值，调用方按它判断；`unavailable` 的措辞可以变。按这个顺序判定，取第一个成立的：

| `unavailable_code` | 条件 |
| --- | --- |
| `disabled` | `[loader.browser] enabled = false` |
| `no_package` | 工具目录里没有 `chromium` 启动器：这个节点没装 ext-core |
| `not_downloaded` | 启动器在，浏览器本体没到 `ready`。浏览器是 ext-core 的在线项 `chromium`：不随包分发，第一次用到时在节点上下载（§6）。还没下载、正在下载、下载失败都是这个值，`unavailable` 和 `download` 按记录文件区分 |
| `no_display` | `display` 是 `virtual`，运行环境里找不到 `Xvnc`（`PATH` 上，或 `OPENDAN_XVNC` 指的文件）：Agent 的容器镜像比浏览器要求的旧 |
| `null` | 上面都不成立。这时 `unavailable` 也是 `null`，除非浏览器在但最近一次启动失败、现在没在运行：那是失败的原因 |

现在的 `unavailable`：

```text
disabled        the browser is switched off for this agent ([loader.browser] enabled = false)
no_package      no `chromium` on this node (it comes with the ext-core extension tools)
no_display      this runtime has no virtual display for the browser (`Xvnc` of TigerVNC is not on PATH; it comes with the Agent's container image)
not_downloaded  the browser is downloaded to this node on its first use (the online item `chromium` of ext-core)
                the browser is being downloaded to this node (42% of 171 MiB)
                the browser's last download to this node failed: <记录里的原因>; its next use asks for it again
```

正在下载的百分比是记录里的 `downloaded_bytes / size_bytes`，记录没有大小时不带括号里那一段。`not_downloaded` 还有两种少见的说明：记录是 `ready` 而目录不在（`the browser's download is recorded as ready, but <目录> is not there: download it again in …`），记录读不出来或 `state` 不认识（`the record of the browser's download (<文件>) …`）。

- 每次调用都现查磁盘，不记“不可用”的结论：浏览器下载好（或 ext-core 装好）之后，下一次 `status`、`ensure`、`acquire` 就可用，不用重启 Agent Service。反过来，记录离开 `ready`（管理员重新下载）期间这些方法回 `browser_unavailable`，已经在运行的浏览器不会因此被停掉。
- `available` 不看 `enabled`：模块关着而浏览器在时是 `available: true`、`unavailable_code: "disabled"`。
- 用 `OPENDAN_CHROMIUM` 指定了可执行文件时（调试和测试）不看在线项，指的文件在就是可用；不在按 `no_package` 报，`unavailable` 里写的是这个路径。
- `version.browser`：浏览器在运行时取它自己报的版本，没在运行时取 ext-core 的 `browser/versions.json`；`version.playwright` 只来自 `versions.json`。取不到的那一项是 `null`（用 `OPENDAN_CHROMIUM` 指到别处的浏览器时没有 `versions.json`）。`versions.json` 随包，所以 `not_downloaded` 时 `version` 照旧有值：`version.browser` 是包声明的、将要下载的那个版本。
- `Tab.title` 是读出来的，不是浏览器推过来的（无头模式下标题变了没有事件）：页面加载完、有人在看（每秒一次）、以及 `status`、`acquire`、交接之前各读一次。

`agent_state` 的来源：

| 值 | 条件 |
| --- | --- |
| `waiting_takeover` | Agent 调了 `request_handover`，用户还没交还 |
| `working` | Agent 持有有效租约 |
| `waiting_answer` | 没有租约，浏览器会话里有 Agent 提出、用户还没回答的问题：这个 Agent 发出的、还开着的 `input` 通知（`ask_user`），来源是浏览器会话（它的 UI Session，或从它开出的 Work、Goal），提问的会话还没结束（结束了的 Work 留下的问题没有人在等）。别的会话里的问题不算：App 让用户到浏览器会话里回答。没绑定浏览器会话时不会是这个值 |
| `done`、`stuck` | Agent 最近一次 `release` 带的 `state`。出现新的租约、接手、交还时清掉 |
| `idle` | 其他 |

`waiting_answer` 不看会话登记表的 `needs_input`：那一项在会话等下一条消息时就是真（每个空闲的对话都是），而在会话等自己提的问题时反而是假。服务端在 `browser.status` 里现查通知，有人在看时每 3 秒查一次。

### 2.2 方法

| 方法 | 参数 | 返回 | 谁能调 |
| --- | --- | --- | --- |
| `browser.status` | `{group_id?, session_id?}` | Status。`group_id` 只能是 `default`，别的回 `no_such_group`；`session_id` 照收，结果一样（每个会话都在 `default`） | owner、Agent |
| `browser.ensure` | `{request_ms?}` | Status；浏览器还没下载好时另带 `download`（见下） | owner、Agent |
| `browser.acquire` | `{session_id}` | `{lease_id, group_id, ttl_ms, expires_at_ms, cdp_url, tabs, active_tab_id}` | Agent |
| `browser.renew` | `{lease_id}` | `{expires_at_ms}` | Agent |
| `browser.release` | `{lease_id, state?, note?}` | `{}`。`state`：`done`、`stuck` | Agent |
| `browser.request_handover` | `{session_id, reason, note?}` | `{group_id}`（`default`）。`reason`：`password`、`captcha`、`other` | Agent |
| `browser.take_over` | `{group_id}` | Group。`group_id` 只能是 `default`，下两个同 | owner |
| `browser.hand_back` | `{group_id}` | Group | owner |
| `browser.hand_to_agent` | `{group_id}` | Group | owner |
| `browser.bind_default` | `{session_id}` | `{default_session_id}` | owner |
| `browser.upload` | `{request_id, zone_path, done?}` | `{}` | owner |
| `browser.download_export` | `{download_id}` | `{obj_id, name, size}` | owner |
| `browser.clear_profile` | `{}` | `{}` | owner |
| `browser.background_run` | `{script_path, url?, args?, timeout_s?}` | `{data}`，见 §7.1 | owner、Agent |
| `browser.page_hint` | `{}` | `{hint, url, title}`，见 §7.2 | owner、Agent |
| `browser.visits` | `{since_ms?}` | `{enabled, visits}`，见 §7.3 | owner、这个 Agent 自己 |
| `browser.things` | `{since_ms?}` | `{enabled, things}`，见 §7.3 | owner、这个 Agent 自己 |
| `browser.visits_set_enabled` | `{enabled}` | `{enabled}` | owner |
| `browser.visits_clear` | `{}` | `{}` | owner |
| `browser.sign_ins` | `{}` | `{sign_ins}`，见 §7.4 | owner、这个 Agent 自己 |
| `browser.sign_in_report` | `{host, signed_in, account?}` | 更新后的那条或 `null`，见 §7.4 | owner、这个 Agent 自己 |
| `browser.sign_out_site` | `{host}` | `{cookies}`，见 §7.4 | owner、这个 Agent 自己 |
| `browser.storage` | `{}` | `{profile_bytes, downloads_bytes, measured_at_ms}`，见 §7.5 | owner、这个 Agent 自己 |

- `status` 不启动浏览器。`ensure` 没在运行就启动。
- 浏览器还没下载好时，`ensure` 不启动、也不在这次调用里等下载（kRPC 每次 60 秒内返回）：没有比记录更新的未答请求就经 control-panel `ext_tools.download` 给本节点发一次下载请求（任何已登录的身份都可以发，不要 owner 密码），然后立刻回 Status，带 `download: {package, item, state: "downloading", downloaded_bytes, size_bytes, request_ms}`。调用方下一次带上这个 `request_ms` 再调 `ensure`，直到回的 Status 里没有 `download`（下载好了，浏览器照常启动）。这次请求的下载失败了就回 `browser_unavailable`（`not_downloaded`），`message` 是记录里的原因；节点连续失败后在间隔内答复的请求，原因里带着下次重试的时间。下载中途节点本地记录看不到进度时（Docker 在 VM 里的卷），进度取 control-panel `ext_tools.status` 里节点的上报。`agent-browser` 每 2 秒调一次，每 10 秒往 stderr 打一行进度（ext-core 新版本起）。`acquire` 也会启动（等于先 `ensure`）；用户接手着的时候先回 `user_in_control`，不为此启动浏览器。
- `cdp_url` 给 `chromium.connectOverCDP` 用，是这个服务上这个租约的入口：`<OPENDAN_BROWSER_RPC>/browser/cdp/<lease_id>`（§2.5）。Playwright 先读它的 `json/version`，再连上它给的 WebSocket（`…/browser/cdp/<lease_id>/devtools/browser`），服务端把消息原样转给浏览器。`json/list` 原样转发浏览器自己的标签页列表（`agent-browser` 连不上时用它找出因为弹框没人回应而卡住的标签页；列表里的地址是浏览器自己的端口，只用于这种诊断）。只收本机回环地址上的连接；租约无效时回 `lease_lost`。租约一结束（`release`、过期、`take_over`、`request_handover`、浏览器停掉），这个租约的连接立刻被服务端关掉：正在执行的命令马上失败，之后的命令到不了浏览器，用户接手时不用等 Agent 停手。服务端没有 `OPENDAN_BROWSER_RPC` 时（测试）`cdp_url` 是浏览器自己的 `http://127.0.0.1:<端口>`。这只是让交接干净，不是安全边界：同一个运行环境里自己去找浏览器端口的进程拦不住。
- `active_tab_id` 是当前的标签页，没有标签页时为 `null`。`acquire` 不替 Agent 开标签页。
- 再次 `acquire`（同一个会话或别的会话）得到另一个租约，原来的照旧有效：几个会话同时操作的是同一组标签页。`renew`、`release` 用到已经过期或被作废的租约回 `lease_lost`（`release` 带的 `state` 这时不生效）。浏览器停掉或崩溃时，所有租约作废。
- `request_handover` 作废全部租约，并置 `user_hold`。
- `session.stop {sid}` 作废 `sid` 持有的全部租约（§5.2），别的会话的租约不变。
- `take_over` 作废租约，置 `user_hold`。`hand_back`、`hand_to_agent` 清 `user_hold` 和 `handover`。两者只差写给会话的记录（§2.4）。
- `bind_default` 把浏览器会话绑定到一个 MessageHub 会话，落盘在 `groups.json`。只改 `default_session_id`：标签页、租约、接手都不变。重复绑定同一个会话没有效果。改了绑定时，新绑定的会话已有的、手册里没有 `browser` 的 UI Session 按 §1 归档。`session_id` 是 `default` 或以 `_` 开头时回 `invalid_argument`。
- `groups.json` 只存 `default` 一组。加载时别的组（每个会话一组时的旧文件）的标签页和接手状态都不恢复。
- `clear_profile` 停掉浏览器，删除用户数据目录和缓存目录（下载目录不动），登录过的网站（§7.4）的记录一起删掉。标签页还在，下次启动时重开，登录状态没有了。它不重新启动浏览器：App 清除之后接着调 `browser.ensure`。
- 没人处理的 JS 弹框由服务端立刻关掉：弹框所在的组没有人在看、操作方也不是 Agent 时，`beforeunload` 按“离开”处理，其他按取消处理。有人在看的留给屏幕（§3.4）；操作方是 Agent 的留给 Agent 的 Playwright，租约结束时还开着的照上面关掉。开着的弹框会卡住它的页面，也会卡住任何一个 `connectOverCDP`，不分组。
- “owner”一列的方法在 `is_owner_only` 里（屏幕的握手和上传按同样的规则校验，方法名是 `browser.screen`、`browser.upload`）。“Agent”一列的方法 owner 也能调；Agent 自己的 App 身份不论对 owner 目录是只读还是读写都调得通。主人名下别的 Agent 按 Agent Service 通用的规则：读写权限的都能调，只读权限的只能调 `status`、`page_hint`。主人在浏览器里做了什么的几个方法例外（`is_own_only`）：`visits`、`sign_ins`、`sign_in_report`、`sign_out_site`、`storage`，别的 Agent 不论权限都被拒，只有 owner 和这个 Agent 自己调得通（这个 Agent 是只读权限时也能调 `sign_in_report`、`sign_out_site`，同 `acquire`）。

### 2.3 错误

错误走 Agent Service 现有的线格式：kRPC 的 `error` 里是 JSON 文本 `{"kind", "code", "message"}`。浏览器模块的错误都带一个稳定的 `code` 字段；`kind` 是 Agent Service 通用的分类（`no_such_*` 是 `not_found`，`lease_lost`、`invalid_argument` 同名，其他是 `other`），调用方按 `code` 判断。

| `code` | 含义 |
| --- | --- |
| `browser_unavailable` | 这个 Agent 现在没有浏览器可用（`message` 里有原因）。模块关着、节点没装 ext-core、浏览器还没下载好、运行环境没有虚拟显示器这四种，错误的 JSON 另带 `unavailable_code`（`disabled`、`no_package`、`not_downloaded`、`no_display`，含义和 `message` 同 §2.1 的 Status）：`{"kind": "other", "code": "browser_unavailable", "unavailable_code": "not_downloaded", "message": "…"}`。浏览器起不来、中途断了、Agent Service 正在退出这些没有这个字段 |
| `invalid_argument` | 参数缺失或取值不对，或浏览器拒绝了这条命令（比如打不开的网址） |
| `user_in_control` | 用户接手着，`acquire` 失败 |
| `lease_lost` | 租约过期或被作废 |
| `no_such_group`、`no_such_tab`、`no_such_request`、`no_such_download` | 引用的对象不存在 |
| `too_many_tabs` | 超过 `max_tabs` |
| `upload_too_large` | 上传超过上限 |
| `other` | 上面都不是的失败 |

### 2.4 写给会话的记录

隐式半订阅 `_browser`（每个会话都有，不用声明，已有的会话也有），来源 `system:browser:default`，只保留最新一条，在下一次输入前呈现，不单独触发推理。记录投给浏览器会话的 UI Session（§1）；没绑定浏览器会话、或它还没有 UI Session 时不写。别的会话不收：在别的会话里操作浏览器的 Agent 从 `agent-browser` 的退出码知道用户接手了。`event` 是 `take_over`、`hand_back`、`hand_to_agent`，`summary` 以 `[browser]` 开头。

| 时机 | 内容 |
| --- | --- |
| `take_over` | 用户已接手浏览器，在交还之前不要操作 |
| `hand_back` | 用户已交还，带当前网址和标题；提示先重新读页面 |
| `hand_to_agent` | 用户请 Agent 从当前页面接着做，带当前网址和标题 |

要叫醒 Agent 时，由 App 往浏览器会话里发一条普通消息。

### 2.5 Agent 侧入口

Agent Service 在自己的进程环境里设 `OPENDAN_BROWSER_RPC`，值是本机回环上的 kRPC 地址（`http://127.0.0.1:<端口>/kapi/<agent_id>`）。会话里的命令继承它，用会话的 `BUCKYOS_APPCLIENT_SESSION_TOKEN` 调用，`session_id` 取 `OPENDAN_SESSION_ID`。没有这个变量的地方（其他节点上的会话）用不了常驻浏览器。

`agent-browser`（`publish/exttool/ext-core/browser/agent-browser.mjs`）这样用这些方法：

- 要操作页面的子命令（`run`、`open`、`snapshot`、`screenshot`）依次调 `browser.ensure`、`browser.acquire`，用 Playwright 的 `connectOverCDP(cdp_url)` 连上（经过服务端，§2.2），做完断开，再调 `browser.release`。用户接手时连接被服务端关掉，命令按“被切断”退出：连接断开（或连不上）而失败时，`agent-browser` 先 `renew` 一次，租约已结束就按 `lease_lost`（退出码 5）退出，不当成脚本出错（ext-core 1.3.2 起）。`tabs` 只取租约、不连接。`done`、`stuck` 取到租约后立刻带 `state` 释放。
- 持有租约期间每隔 `ttl_ms / 3` 调一次 `browser.renew`。返回 `lease_lost` 时断开连接、中止脚本，不再 `release`。
- 错误的 `code` 从 kRPC 的 `error` 文本里的 JSON 取：先取 `code`，没有时取 `kind`。
- 连接带 `noDefaults`：Playwright 不改默认上下文的下载行为、媒体模拟和焦点模拟。
- 连接看得见浏览器里所有的标签页。本组的标签页是 `acquire` 返回的 `tabs`、这次连接里新开的、以及它们弹出的窗口。对别组的标签页只做一件事：在上下文上挂一个弹框监听，让 Playwright 不去自动关闭它们的弹框。
- 本组的标签页在连接期间开着焦点模拟（`Emulation.setFocusEmulationEnabled`，随 CDP 会话结束而撤销），所以排在别的标签页后面时也能操作。`screenshot` 会先把标签页切到它所在窗口的最前面。
- 新标签页用 `Target.createTarget {url: "about:blank", newWindow: true}` 开在单独的窗口里，不挤占别的窗口的前台标签页。
- `signin` 不取租约，直接调 `browser.sign_in_report`（§7.4）。
- 连接时任何一个标签页上有没人处理的 JS 弹框，新的 CDP 会话都附着不上去，`connectOverCDP` 会等到超时（30 秒）。超时后命令报错，并列出没有回应的标签页。

## 3. 屏幕

本节按无头浏览器写；有显示器的浏览器（`display: virtual`）哪里不同见 §3.6。

### 3.1 连接

`GET /kapi/<agent_id>/browser/screen` 升级成 WebSocket（`/kapi/opendan`、`/api/opendan` 两个挂载点下也有）。连上后 5 秒内客户端发 `hello`，服务端按 owner 校验令牌（和 kRPC 同一套判定，方法名按 `browser.screen` 算），通过后回 `ready`，否则回 `error` 并关闭。连接看的是这个 Agent 的浏览器，也就是它唯一的组 `default`（§1）。不带 WebSocket 升级头的请求回 400。

- 浏览器没在运行时，`hello` 通过后服务端先把它启动起来（等于 `browser.ensure`），起不来回 `browser_unavailable`（原因是 §2.1 那三种之一时带 `unavailable_code`，§3.3）。
- 连接存在期间算“有人在看浏览器”：浏览器不会因为空闲被停掉，JS 弹框留给屏幕（§3.4）。
- 浏览器崩溃后重启、或者被停掉又启动，标签页的 `tab_id` 全都变了。连接不用重连：服务端先发一条 `running: false` 的 `state`，浏览器回来后发新的 `state`，画面换成新的当前标签页。

文本帧是 JSON，都有 `type`。二进制帧是一张 JPEG，前面总有一条 `frame_meta`。客户端发来的单条消息不超过 1 MiB。

### 3.2 上行

```jsonc
{ "type": "hello", "token": "<会话令牌>", "group_id": "default",
  "viewport": { "width": 412, "height": 915, "mobile": true, "pixel_ratio": 2 } }

{ "type": "ack", "seq": 17 }

{ "type": "input", "kind": "touch", "phase": "start|move|end|cancel",
  "points": [ { "id": 0, "x": 120, "y": 300 } ] }
{ "type": "input", "kind": "mouse", "action": "down|up|move", "x": 10, "y": 20,
  "button": "left|middle|right|none", "click_count": 1, "modifiers": 0 }
{ "type": "input", "kind": "wheel", "x": 10, "y": 20, "delta_x": 0, "delta_y": 120, "modifiers": 0 }
{ "type": "input", "kind": "key", "action": "down|up", "key": "Enter", "code": "Enter",
  "modifiers": 0, "text": "" }
{ "type": "input", "kind": "text", "text": "整段文字" }
{ "type": "input", "kind": "composition", "text": "zhong", "selection_start": 5, "selection_end": 5 }

{ "type": "nav", "action": "url", "url": "https://example.com" }
{ "type": "nav", "action": "back|forward|reload|stop" }

{ "type": "tab", "action": "open", "url": "https://example.com" }   // url 可省，省略时开空白页
{ "type": "tab", "action": "close|activate", "tab_id": "E3F1…" }

{ "type": "viewport", "width": 1280, "height": 800, "mobile": false, "pixel_ratio": 1 }

{ "type": "respond", "request_id": "r12", "result": { /* 见 §3.4 */ } }

{ "type": "quality", "max_fps": 15, "jpeg_quality": 60, "pixel_ratio": 1 }

{ "type": "ping" }
```

- `hello` 的 `token` 在 Zone 之外（`--dev`）可以不带；`group_id` 可以省略，带的话只能是 `default`，别的值回 `bad_hello`；`viewport` 必填。
- 坐标是 CSS 像素，相对当前视口的左上角（页面被缩放时也是屏幕上的位置，和 `frame_meta` 的宽高同一个坐标系）。
- `touch` 的 `points` 是这个事件之后仍然按着的全部触点：`start`、`move` 带全部触点；`end` 带剩下的，最后一指抬起时为空；`cancel` 为空。
- `state.viewport.mobile` 总是 `false`（浏览器不模拟手机），App 因而把触摸换成鼠标：点一下是 `mouse` 的 move、down、up，拖动是 `wheel`。`wheel` 的 `delta_x`、`delta_y` 和 DOM 的 `WheelEvent` 同号（正数向下、向右滚）。`mouse` 的 `move` 带着按住的键（没有按键时 `button: "none"`）。
- `nav url` 的网址不带 scheme 时服务端补 `https://`。组里没有标签页时，`nav url` 等于 `tab open` 带这个网址。
- `tab open` 新开的标签页先是空白页，套上这条连接的视口之后才去网址，所以第一个请求时页面就是这个尺寸。它成为这个组的当前标签页。`close`、`activate` 只能指本组的标签页。
- `modifiers` 是位掩码：Alt 1、Ctrl 2、Meta 4、Shift 8。
- `key` 的 `key`、`code` 用 DOM 的 `KeyboardEvent` 的值（软键盘没有 `code` 时留空）。可打印字符在 `down` 的 `text` 里带上；带 `text` 的按键会打出这个字，不带的只是按键（快捷键、方向键、Backspace）。`Enter` 不带 `text` 时服务端补上回车。
- `text` 是整段上屏的文字（输入法提交的、粘贴的）。`composition` 是输入法组字的中间状态；`text` 为空表示取消组字。组字结束时上屏的文字发 `kind: "text"`，它替换掉正在组的字。
- 视口是这个尺寸的桌面窗口：`viewport.mobile` 不起作用，不模拟手机（不改 UA、不开触屏、设备像素比是 1），手机看时只是窗口窄，页面按宽度排版。标签页的窗口高出页面一条浏览器工具栏（87 个 CSS 像素，`outerHeight - innerHeight`），宽度和页面相同；比浏览器窗口的最小宽度（500）还窄的视口不改窗口的宽度。尺寸取值会被夹到 320–2560 × 320–2560。
- 一个标签页同时只有一个生效的视口：正在看它的连接里，最近设置视口的那一条的。`hello` 和每一条 `viewport` 消息都算设置一次，内容和上次一样也算。别的连接看到的是这个视口下的画面，各条连接的 `state.viewport` 报的都是它；和自己发的不一样，说明画面不是按自己的尺寸排的，想换回来就再发一次 `viewport`。那条连接断开、或者不再看这个标签页之后，标签页换成剩下的连接里最近设置的那个视口，页面按它重新排版；没有连接在看了，标签页保持最后的设置。因为别的连接来了或走了而换视口时，页面不重新加载。帧的 `pixel_ratio` 和画质（`jpeg_quality`）算视口的一部分：标签页按生效视口那条连接的值出帧，`state.viewport` 带着生效的 `pixel_ratio`。`quality` 消息改的是这条连接自己的值，不算设置视口：这条连接的视口正在生效时马上用上，否则等它的视口生效时（别的连接走了，或者它再发 `viewport`）才用上。
- `pixel_ratio`（`hello.viewport`、`viewport`、`quality` 里都可以带）是客户端要的帧的像素密度：一个 CSS 像素对应帧里几个像素，取 1–2（超出的夹进来，保留两位小数）。`hello` 不带是 1；`viewport`、`quality` 不带时沿用这条连接上一次的值。它只改帧，不改页面：布局、`innerWidth`、`devicePixelRatio`（仍是 1）、输入坐标都不变。做法：浏览器有两块屏（§6 的 `--screen-info`），第二块的像素密度是 2。生效值大于 1 时服务端把标签页的窗口挪到第二块屏，再重套一次视口（挪窗口会冲掉设备模拟），截屏流就按 2 倍出帧；在 1 和 2 之间时截屏流再用 `maxWidth`、`maxHeight` 缩到这个倍数；回到 1 时挪回第一块屏。密度变了，截屏流重开一次（会出一帧）。代价见 §3.5。副作用：密度大于 1 的期间（没有连接在看之后也保持），Agent 的 Playwright 截图也是这个密度的像素（`page.screenshot()` 的宽高翻倍）；Agent 操作时设备模拟会失效（见下面 Playwright 那条），这期间页面的 `devicePixelRatio` 是这块屏的 2；页面在挪窗口时收到一次尺寸不变的 `resize`；`screen.isExtended` 恒为真。
- 改视口不重新加载页面（浏览器的身份不随看它的设备变）。
- Agent 的 Playwright 截一张图，页面上的设备模拟就失效了（Chromium 按截图那条调试会话的状态恢复）：设备像素比、`screen` 的尺寸回到没模拟的样子，没有 viewport meta 的页面连布局宽度和帧的尺寸都变。所以这个组的操作方从 `agent` 回到 `user` 时（租约被释放、过期、被接手作废），服务端给正在看的标签页把生效的视口重套一次（连同窗口所在的屏），不重新加载页面；连接开始显示一个标签页时也重套。Agent 操作期间不重套（会和它正在截的图打架），这段时间画面可能是窗口的尺寸而不是视口的。
- `quality`：`max_fps` 取 1–30，默认 15；`jpeg_quality` 取 10–95，默认 60；`pixel_ratio` 见上。三个字段都可以省略，和这条连接上一次的值一样时什么都不做。`max_fps` 只管发给这条连接的帧；`jpeg_quality`、`pixel_ratio` 是标签页的，按上面的规则取生效视口那条连接的。客户端怎么按网速调它们见 §3.5。
- 操作方是 `agent` 时，`input`、`nav`、`tab` 被丢弃，服务端回一条 `error`（`code: "agent_in_control"`），每秒最多一条。`ack`、`viewport`、`quality`、`respond`、`ping` 照常处理。

### 3.3 下行

```jsonc
{ "type": "ready", "state": { /* 同 state 消息去掉 type */ } }

{ "type": "frame_meta", "seq": 17, "tab_id": "E3F1…", "width": 412, "height": 915 }
// 紧跟一个二进制帧

{ "type": "state",
  "group": { /* Group，§2.1 */ },
  "active_tab_id": "E3F1…",
  "url": "https://example.com/", "title": "Example", "loading": false,
  "can_go_back": true, "can_go_forward": false,
  "viewport": { "width": 412, "height": 915, "mobile": false, "pixel_ratio": 2 },   // 当前标签页生效的视口，不一定是这条连接发的；mobile 总是 false
  "running": true }

{ "type": "request", "request_id": "r12", "kind": "select|dialog|file_chooser|download",
  "tab_id": "E3F1…", /* 各 kind 的字段见 §3.4 */ }
{ "type": "request_closed", "request_id": "r12" }    // 请求已经失效（页面走了、别处处理了）

{ "type": "focus", "tab_id": "E3F1…", "editable": true, "input_type": "text",
  "rect": { "x": 20, "y": 300, "width": 300, "height": 40 } }

{ "type": "error", "code": "agent_in_control", "message": "…" }

{ "type": "pong" }
```

- 状态一变就发 `state`，内容是全量；没变不发。会让它变的有：组的状态（操作方、接手、Agent 状态、租约、标签页列表）、当前标签页、它的网址、标题、是否在加载、能不能前进后退、当前标签页生效的视口（§3.2；组里没有标签页时是这条连接自己的）、浏览器是否在运行。组里没有标签页（或浏览器没在运行）时 `active_tab_id` 是 `null`，`url`、`title` 是空串。
- `frame_meta` 的 `width`、`height` 是 CSS 像素，和输入坐标同一个坐标系；JPEG 自己的像素尺寸是它们乘以生效的 `pixel_ratio`（§3.2；1 倍时两者相等，1 和 2 之间时可能差 1 个像素）。客户端按 `width`、`height` 显示，坐标也按它们换算，不看 JPEG 的像素。`seq` 每条连接从 1 递增。
- `focus`：当前标签页里获得焦点的元素变了。`editable` 为真表示它能输入文字（`input`、`textarea`、`contenteditable`），这时带 `input_type`（`input` 的 `type`，另有 `textarea`、`contenteditable`）和它在视口里的位置 `rect`（整数）；焦点离开可编辑元素时发 `editable: false`。App 据此弹出和收起软键盘。切换标签页、页面跳转后服务端重发一次。算作能输入文字的 `input` 类型：`text`、`search`、`url`、`tel`、`email`、`password`、`number`、`date`、`time`、`datetime-local`、`month`、`week`（日期时间这几种第一期当文本框用）；只读、禁用的不算。
- 重连之后，还没处理完的 `select`、`dialog`、`file_chooser` 请求由服务端在 `ready` 之后重发；`download` 不重发。
- 握手阶段的 `error.code`：`hello_timeout`、`bad_hello`、`unauthorized`、`browser_unavailable`，发完就关闭连接。
- `code` 是 `browser_unavailable` 的 `error`，握手阶段的和握手之后的一样，原因是模块关着、节点没装 ext-core、浏览器还没下载好时另带 `unavailable_code`（§2.1、§2.3）：`{ "type": "error", "code": "browser_unavailable", "unavailable_code": "not_downloaded", "message": "…" }`。别的原因没有这个字段。
- 握手之后的 `error.code`，连接不关闭：`agent_in_control`；`bad_message`（不是 JSON、不认识的 `type`、字段不对）；以及做不成的 `nav`、`tab`、`respond` 带的 §2.3 的错误码（`no_such_tab`、`too_many_tabs`、`invalid_argument`、`browser_unavailable`、`no_such_request`）。
- 客户端 30 秒没有任何上行帧，服务端关闭连接。客户端空闲时每 10 秒发 `ping`，服务端回 `pong`。服务端的一条消息 10 秒发不出去（客户端不收）也关闭连接。

### 3.4 页面之外的请求

| `kind` | `request` 里的字段 | `respond.result` |
| --- | --- | --- |
| `select` | `multiple`、`options: [{index, label, selected, disabled, group?}]`、`rect: {x, y, width, height}` | `{selected: [index…]}`，取消时 `{cancel: true}` |
| `dialog` | `dialog_type: alert\|confirm\|prompt\|beforeunload`、`message`、`default_prompt?` | `{accept: bool, prompt_text?}`。60 秒没有回应时服务端按 §2.2 的规则关掉它并发 `request_closed` |
| `file_chooser` | `multiple`、`accept: [".png", "image/*"…]` | 选好后调 `browser.upload` 或 PUT 上传（§4），不用 `respond`；取消时 `respond {cancel: true}` |
| `download` | `download_id`、`name`、`size`、`state: completed\|failed` | 不用回应。要存到 Zone 时调 `browser.download_export` |

请求发给正在看这个标签页所在组的每一条连接。`select`、`dialog`、`file_chooser` 是等回应的：有一条连接回应了（或请求失效了），所有收到过它的连接都会收到 `request_closed`，回应的那一条也收到。对已经结束的请求再 `respond` 得到 `error`（`no_such_request`）。一个标签页同一种请求同时只有一个，新的来了旧的就结束。标签页关了、浏览器停了，它的请求全部结束；页面跳到别的文档，它的 `select` 和 `file_chooser` 结束。`request_id` 在 Agent Service 重启之后不延续。

`select`：

- 服务端给每个文档注入一段脚本（在单独的隔离环境里，页面自己的脚本看不到它），拦下对下拉框的点按和打开它的按键（空格、回车、F4、Alt+上下）。只拦下拉框（不是 `multiple`、`size` 不大于 1）：列表框本来就画在页面里。所以现在 `multiple` 总是 `false`。
- 只有组里有人在看、操作方是用户时才发；Agent 操作时页面里的下拉框点了没有反应（Agent 用 Playwright 的 `selectOption`）。
- `options` 按文档顺序，最多 2000 项；`group` 是所在 `<optgroup>` 的标签，`disabled` 把 `<optgroup>` 的禁用算进去。`rect` 是下拉框在视口里的位置（整数）。
- 回应后服务端在页面里设值；值变了才派发 `input` 和 `change`（和浏览器自己的行为一致）。取消时什么都不做。
- 跨站的 iframe 里的下拉框拦不到（它在别的渲染进程里），第一期不处理。

`dialog`：

- 弹框所在的组有人在看时才发（没人看的按 §2.2 立刻关掉）。连接连上时已经开着的弹框（Agent 操作时页面弹出来的）在 `ready` 之后发。
- `default_prompt` 只有 `prompt` 带。`respond` 的 `prompt_text` 只在 `accept: true` 时有用。
- 触发弹框的那次输入不会卡住连接：弹框开着的时候 `ping`、`respond` 照常。
- Agent 操作时弹框也会发给屏幕，用户可以回应；Agent 的 Playwright 先处理掉的，屏幕收到 `request_closed`。

`file_chooser`：

- `accept` 取自 `<input type="file">` 的 `accept` 属性，按逗号分开；没有时是空数组。不是由 `<input type="file">` 打开的文件选择（`showOpenFilePicker`）不发请求。
- `browser.upload` 的 `zone_path` 是 Zone 文件系统里的路径（`cyfs://` 引用去掉前缀，如 `/home/Documents/a.pdf`），服务端用调用者的令牌读它：和 Desktop 读 Zone 文件走同一个接口（nfs-server 的 `stat` 加 `/nfs/v1/read/<node_id>`）。读不到（不存在、没有权限、是文件夹）回 `invalid_argument`。
- 一个请求可以收多个文件：依次上传，最后一次带 `done`（kRPC 里 `browser.upload {request_id, zone_path, done: true}`；PUT 里 `?done=1`）。只传一个文件时直接带 `done`。带 `done` 的那次返回时，文件已经一起交给页面的输入框，请求结束。
- `multiple: false` 的请求只收一个文件，`multiple: true` 的最多 32 个，多了回 `invalid_argument`。每个文件不超过 100 MiB（`upload_too_large`）。没传成的文件不占名额，可以重传。
- 页面看到的文件名是上传时给的名字（`zone_path` 的最后一段、PUT 的 `name`），去掉路径部分。
- 文件先存在浏览器目录的 `uploads/<request_id>/` 下。取消或失败的请求立刻删；已经交给页面的要留到页面真正读它的时候（提交表单时才读），所以在标签页关闭、浏览器停止时删，否则至少留 1 小时。

`download`：

- 下载的文件在浏览器的下载目录里，按 `download_id` 命名。完成时发 `state: "completed"`，`size` 是文件的字节数；被取消或失败时发 `state: "failed"`。
- 找得到是哪个标签页触发的，就发给它所在的组，`tab_id` 是它；找不到时 `tab_id` 是空串，发给每一条连接。
- 服务端记着最近 64 个下载，每个留 24 小时，过了就连文件一起删。记录在内存里，Agent Service 重启后以前的 `download_id` 都不认（`no_such_download`）。
- `browser.download_export` 把文件登记成命名对象，绑进这个 Agent 的 `artifacts` 桶，再把它交给调用者（nfs-server 的 `grant_holdings`），返回 `{obj_id, name, size}`。App 拿 `obj_id` 走 `useSaveToZone`，由用户自己的会话 `commit_object` 存进 Zone。交给调用者这一步要 nfs-server 的 `obj://ndm/grant`，按现在的 RBAC 它不总是成立（Agent 是只读权限、或 owner 不是管理员时没有这一项）：被拒绝时只记日志，`obj_id` 照常返回。owner 是管理员时不受影响（管理员的会话读得到任何对象）；owner 是普通用户时 `commit_object` 会被拒绝，要等 RBAC 补上。

权限不是这里的请求：页面要的权限由浏览器自己处理，服务端不在页面里注入脚本、不替用户拒绝。无头浏览器没人看得到它的权限提示，请求一律被拒（`permissions.query` 先是 `prompt`，请求过后是 `denied`），App 不会收到通知；有显示器的浏览器把提示画在显示器上（§3.6）。

### 3.5 帧的节奏

服务端手里最多有一帧没被 `ack`。新帧到了而上一帧还没确认，只留最新的一帧，旧的丢掉。另有帧率上限（默认每秒 15 帧，`quality` 可以调，最高 30）。客户端画完一帧再发 `ack`。

- `ack` 的 `seq` 大于等于最近发出的那一帧才算确认；确认更早的帧不放行下一帧。
- 客户端一直不 `ack`，服务端就不再发帧（`state`、`request` 这些照发）。
- 页面不变就没有新帧。客户端确认之后，服务端手里有比它新的画面才发。输入框有焦点时也一样：浏览器启动时关掉了光标闪烁（`--disable-blink-features=CaretBlinking`），光标常亮，不会每半秒出一帧。
- 切换标签页后的第一帧是新标签页当时的画面，`frame_meta.tab_id` 说明是哪个标签页的。
- 页面重新加载、换了渲染进程之后浏览器有时不出新帧。服务端在页面加载完 0.4 秒内没等到帧时把截屏流重开一次（重开一定会出一帧），所以这种情况下画面会晚不到半秒。标签页换了视口之后也一样：套完 0.4 秒内没等到新尺寸的帧就重开一次。
- 几条连接看同一个标签页时共用一路截屏流，各自按自己的 `ack` 和帧率取帧；画面是同一个视口下的（§3.2），`frame_meta` 的宽高是那个视口的。
- 帧的代价（手机 412×780、画质 60、每秒 15 帧，Chromium 159；测试页是小字和输入框，动画是一个方块来回滑，每帧都是整屏）：

  | `pixel_ratio` | 帧的像素 | 静止的一帧 | 动画时 | 动画时浏览器的 CPU |
  | --- | --- | --- | --- | --- |
  | 1 | 412×780 | 20.9 KB | 310 KiB/s | 0.29 核 |
  | 1.5 | 618×1170 | 36.9 KB | 540 KiB/s | 0.73 核 |
  | 2 | 824×1560 | 56.3 KB | 840 KiB/s | 1.07 核 |

  同样的画面，画质 30、40、70 的字节约是画质 60 的 0.71、0.82、1.12 倍。没有连接在看（没有截屏流）时，标签页在哪块屏上 CPU 都一样。

客户端建议（服务端不依赖这些，Desktop App 现在这样做，见 `src/frame/desktop/src/app/agent-browser/screen/quality.ts`）：

- 档位从清楚到省：清晰（`pixel_ratio` 取设备的像素比，最多 2，像素比不到 1.5 时取 1：1.25 这样的屏换来的清晰有限，服务端却要在 2 倍屏上画再缩小，CPU 约 2.5 倍；画质 70；每秒 15 帧）、标准（1、60、15）、省流（1、40、8）、极省（1、30、3）。用户可以固定选“清晰”或“省流”，默认“自动”。换档用一条 `quality` 同时发这三个值；`hello.viewport` 带当前档的 `pixel_ratio`，`ready` 之后马上发一次 `quality`。
- “自动”按帧本身量网速：一帧从 `frame_meta` 到它的 JPEG 收齐用的时间（传输）、从收齐到画完发 `ack` 的时间（绘制）、字节数。换档时已经在路上的那一帧还是旧档的，不算。
- 降档要快：最近 3 秒的帧平均传输超过 250 毫秒，或有一帧超过 700 毫秒，或传输加绘制占了这 3 秒的 70% 以上，或平均绘制超过 120 毫秒，马上降一档。
- 升档要稳：最近 10 秒至少 2 帧、合计至少 16 KB，按上面的字节倍数推算上一档的平均传输不到 100 毫秒、绘制（按像素数推算）不到 50 毫秒、占用不到 35%，连续 5 秒都这样才升一档。降档后 10 秒内不升；升档后 60 秒内又降了，这个等待加倍，最多 2 分钟，2 分钟没降过就回到 10 秒。没有帧时不升也不降。
- 这些数值只在 mock 的限速上验证过，真实的弱网还要再调。

### 3.6 有显示器的浏览器

`display` 是 `virtual` 时（§1、§6），屏幕看的是浏览器所在的整块虚拟显示器，用户在显示器上操作。连接、握手、`state`、`ack`、帧的节奏、`nav`、`tab`、`respond`、接手的规则不变，下面这些不同：

- 帧：显示器的画面（浏览器的窗口，带它自己的标签栏、地址栏、弹出的窗口、对话框、下拉列表、权限提示）。`frame_meta` 的 `width`、`height` 是显示器的 CSS 尺寸，坐标都相对显示器左上角；`tab_id` 是组的当前标签页。几条连接看到的是同一块显示器。
- 视口：最近设置视口的那条连接的 `width`、`height` 就是显示器的 CSS 尺寸，浏览器的窗口铺满它（页面打开的弹出窗口保持自己的大小，挪进显示器里）。宽度至少 500（浏览器的窗口不比这更窄），更窄的视口得到 500 宽的显示器，由 App 缩小显示。`mobile` 不起作用：不模拟手机，不改 UA，不开触屏，不重新加载；`state.viewport.mobile` 总是 `false`，App 因而把触摸换成鼠标和滚轮（§3.2）。改视口时浏览器的窗口跟着变，页面像在桌面上拖窗口一样重排。
- 像素：浏览器按固定的设备像素比画（`Status.device_scale_factor`，§6），页面的 `devicePixelRatio` 就是它，不随连接和网速变。连接要的 `pixel_ratio`（取 1 到设备像素比）只决定帧缩到多大：显示器本来的像素按比例缩小后编码。
- 输入：`mouse` 是显示器上的指针（按下的键随消息）；`wheel` 换成滚轮的格数（每格 53 个 CSS 像素，不足一格的留到下一次）；`key` 换成 X 的 keysym 按下、抬起，消息的 `modifiers` 先同步成按住的修饰键；`text` 一个字符一个字符地打（非拉丁字符由 Xvnc 临时映射到空闲的键上）；`composition` 不处理：输入法自己显示组字，上屏的文字作为 `text` 到页面。`touch` 也收：没移动就是在按下处点一下，移动超过 8 个 CSS 像素就是反方向的滚轮。
- 页面之外的请求（§3.4）：没有 `select`、`dialog`。下拉列表、JS 弹框、权限提示都是浏览器自己的，画在显示器上，用户直接点；权限的选择由浏览器记在用户数据里，不再一律拒绝。`file_chooser` 照旧由服务端拦下、交给 App 上传本机或 Zone 的文件（页面拿到的仍是那几个文件）；`download` 照旧。没人在看、也不是 Agent 在操作时开着的 JS 弹框照 §2.2 关掉，只因为它会卡住 Agent 的 `connectOverCDP`。
- `focus`：仍由服务端在单独隔离环境里的脚本报告（只监听焦点，不拦任何事件、不改页面的 API），`rect` 是显示器上的坐标。
- 浏览器之外的显示器：服务端用它自己到显示器的 VNC 连接（只有服务端能打开的本地套接字），浏览器的调试连接只用来列标签页、读网址标题、导航、上传文件、管窗口的大小和前后（组的当前标签页的窗口在最前），不用来出帧和输入。

## 4. 本机文件上传

`PUT /kapi/<agent_id>/browser/upload/<request_id>?name=<文件名>[&done=1]`，请求头 `Authorization: Bearer <会话令牌>`，请求体是文件的字节。按 owner 校验（和 kRPC 同一套判定，方法名是 `browser.upload`）。上限默认 100 MiB，超了回 413 和 `upload_too_large`。成功回 200 和 `{}`。

- `request_id` 是 `file_chooser` 请求的 id。`name` 是页面看到的文件名，必填，按 URL 编码；`done=1`（或 `done=true`）表示这是这个请求的最后一个文件（§3.4）。
- 请求体边收边写盘。`Content-Length` 超过上限时不读请求体直接回 413；没有 `Content-Length` 的，收到超过上限时中止。
- 失败时正文是 `{"code", "message"}`：

| 状态 | `code` | 情况 |
| --- | --- | --- |
| 400 | `invalid_argument` | 没有 `name`；这个请求不再收文件（单选的已经有一个，或超过 32 个） |
| 401 | `unauthorized` | 没带令牌 |
| 403 | `unauthorized` | 令牌不是 owner 的（包括 Agent 自己的 App 身份） |
| 404 | `no_such_request` | 没有这个 `file_chooser` 请求，或它已经结束 |
| 413 | `upload_too_large` | 超过上限 |
| 503 | `browser_unavailable` | 这个 Agent 没有浏览器；正文另带 `unavailable_code`（§2.3） |
| 500 | `other` | 写盘失败 |

## 5. 网址规则和 App

### 5.1 网址规则

Spider 库（[Spider Library Protocol](<Personal Site Protocol.md>)）的来源按网址匹配，「Agent 浏览器」App 判断一个网址属于哪个源站，用的是同一套规则。重排已经删除：用户的重排桶、`reflow.<zone>` 主机、兜底页（“只整理这一页”）、`browser.reflow_state` 和 `reflow` 命令都没有了，桶里留下的对象不迁移，也没人再读。

- 只有 `http`、`https` 的网址适用。别的 scheme、解析不了的网址、主机名里有 `a-z`、`0-9`、`.`、`_`、`-` 以外字符的网址（IPv6 字面量在内）都不在规则之内。
- 规范化网址：按 WHATWG URL 解析后再序列化，去掉片段、用户名和密码。序列化的结果是：scheme 和主机名小写，默认端口去掉，空路径是 `/`，`.` 和 `..` 段折叠，非 ASCII 字符写成百分号编码。查询串原样保留，参数不排序。JS 的 `URL` 和 Rust 的 `url` crate 都这样实现，下面的向量在 Deno 和 `url` 2.5.8 上核对过。
- `<site>`：规范化网址的主机名（不带端口，去掉末尾的点），点换成短横线；换完不含短横线的加后缀 `-host`。`www.facebook.com` → `www-facebook-com`，`localhost` → `localhost-host`。不同的主机名可能得到同一个 `<site>`（`a-b.com` 和 `a.b.com`）。
- `<page>`：规范化网址（UTF-8）的 SHA-256 的前 16 个十六进制字符，小写。
- 匹配规则（Spider 库 `spider.json` 的 `sources[].match` 用它）：`host` 是小写的主机名，不带端口；`path` 以 `/` 开头，是通配：`*` 匹配任意一段字符（含 `/`，也可以是空的），其余字符按原样比较，区分大小写，要从头到尾对上；省略等于 `/*`。比较的是规范化网址的主机名（去掉末尾的点）和序列化之后的路径（百分号编码的形式），不含查询串。
- 这些算法有一份共用的测试向量 [`fixtures/reflow_vectors.json`](../../../test/opendan/fixtures/reflow_vectors.json)（文件名和字段名是一期留下的）：`normalize` 是一组 `{url, normalized, site, page}`，`invalid` 是不在规则之内的网址，`match` 是一组 `{manifest_match, url, matches}`。`site` 命令（`src/tools/buckyos-agent/lib/reflow.ts`）的测试用它，Desktop 的 App（`site/urls.ts`）按它实现、在 e2e（`agent-browser.urls.spec.ts`）里核对。

### 5.2 App 的外壳

舞台上只有两样：网页（屏幕，§3）和主页（App 自己画）。和 Agent 说话在对话框里，不再是一个模式。

- 启动参数：`agent`、`mode`（`home` | `page`）、`url`、`chat`、`upgrade`、`source`、`garden`、`thread`。链接写成 `/?agent_browser=<agent>[&mode=home|page][&url=…][&chat=1][&upgrade=…][&source=…][&garden=…][&thread=…]`。不带 `mode` 时打开上次的网页（连上浏览器，看到的是上次的当前标签页）；浏览器里一个标签页都没有、或浏览器不可用时显示主页。`url` 一律在浏览器里打开。`chat=1`：打开时带着对话框。`upgrade`（打开升级面板）、`source`（到 HomeStation 看这个源站的全部 Feed）、`garden`（打开这个花园 App）、`thread`（打开这个画报最新一期的画布）由主页读到数据后处理，带了它们 App 先显示主页。
- 主页不启动浏览器、不连屏幕、不调 `browser.ensure`：浏览器停着、不可用时照常能看。它显示通知与系统情况、Agent 待办（§5.3）、画报和花园、登录过的网站（§7.4）、源站、统计（存储用 §7.5）。来源的同步时间、需要登录、升级请求、来源管理读的是 Spider 桶里的 `_data`（Spider Library Protocol §3）；来源的暂停、恢复、立即同步由 App 用主人的会话直接调 `goals.job_set_enabled`、`goals.job_run`（Agent State Protocol §9.9），不经过 Agent。在主页的地址栏输入地址，就在浏览器里打开它并离开主页。
- 「＋」（桌面在地址栏尾部，手机在地址行尾）只管交办新任务。有网页时先出一张列表，两项：“让 Agent 在这个网站上办一件事”（写一句话，发 §5.4 的第一条消息）、“把本站加入源站”（发加入源站的消息；网站已是源站时这一项是“已是源站”，按下去到 HomeStation 看它的 Feed；正在加入的不能重复加）。哪一项在前由 `browser.page_hint`（§7.2）决定：`task` 时办事在前，其他时候加入源站在前。在主页、空白标签页时直接是办事的输入框，任务不带网页。确认按钮写明会发生什么：Agent 空闲时“交给 Agent”，忙时“加入队列”。
- 交办时 Agent 空闲、队列里没有等着的：先 `browser.hand_to_agent`，再发消息，网页交到 Agent 手里。Agent 在做一件时只发消息，任务排队（§5.3），网页不换手，主人接着用。
- 对话框的内容是浏览器会话。桌面在舞台右侧，网页留在旁边可以继续用；手机从底部拉出。

**头像。** 桌面在顶栏，和 Agent 的名字是同一个可点区域；手机是舞台右下角的浮动按钮。边框的颜色是 Agent 操作浏览器的状态。“在操作”按任务算：浏览器会话里有运行中的任务（`session.work_tree`，§5.3），不看租约（一件任务的两条命令之间租约是放掉的）。

| 状态 | 判定 | 边框 | 点头像 |
| --- | --- | --- | --- |
| 空闲 | 没有运行中的任务，`user_hold` 为假 | 无 | 打开对话框 |
| Agent 在操作 | 有一件任务在运行 | `--cp-accent`，缓慢闪动 | 菜单：暂停交还、停止交还、打开聊天框 |
| 主人接手着 | `user_hold`：任务被暂停交还，或 Agent 请主人接手（登录、验证码） | `--cp-warning` | 菜单：让 Agent 继续、停止任务、打开聊天框 |
| Agent 在等回答 | `agent_state` 是 `waiting_answer` | `--cp-warning` | 打开对话框，在那里回答 |
| 卡住了 | `agent_state` 是 `stuck` | `--cp-danger` | 打开对话框，Agent 在那里说了卡在哪 |

颜色不是唯一的表达：悬停提示和读屏文字写明状态，菜单最上面一行写谁在操作、Agent 在做什么、为什么请主人接手。

菜单项用的都是已有的方法。`sid` 是运行中那件任务的 Work 会话（浏览器会话的当前任务，MessageHub 工作卡片上暂停 / 停止按的那一个）：

| 项 | 调用，按顺序 | 结果 |
| --- | --- | --- |
| 暂停交还 | `session.pause {sid}` → `browser.take_over {group_id: "default"}` | Work 暂停，网页归主人（`user_hold`）。主人做完 Agent 做不了的一步后按“让 Agent 继续” |
| 停止交还、停止任务 | `session.stop {sid, scope: "session"}` → 主人接手着时 `browser.hand_back` | Work 结束成 `stopped`，网页归主人，`user_hold` 为假，头像回到空闲；队列停住（§5.3） |
| 让 Agent 继续 | `browser.hand_back` → Work 有没关的问题时回答它（`notify.list {kind: input, session_id: sid}` 里最新的一条，答主人写的话，没写就答 `Done. Go on.`；更早还开着的几条 dismiss），没有问题而主人写了话时 `session.post {sid, text}` → 主人暂停过时 `session.resume {sid}` | 网页回到 Agent 手里，Work 接着做，先重新读页面 |
| 打开聊天框 | — | 打开对话框，任务照常 |

服务端的行为，也就是顺序为什么这样：

- `session.pause` 是一条控制输入，在 Work 的下一个检查点（一轮推理或一次工具调用结束）才生效，正在执行的命令（比如一条 `agent-browser run`）不会因此停下。`browser.take_over` 立刻作废全部租约、关掉 Agent 到浏览器的连接，正在执行的 `agent-browser` 命令马上以退出码 5 结束，Work 于是走到检查点、按暂停停下。先暂停再接手：反过来的话，Agent 拿到“被切断”的结果还会再推理一步。
- `session.stop` 立刻打断 Work 正在执行的命令：工具的进程组收到 `SIGKILL`，`agent-browser` 来不及 `release`。所以服务端在 `session.stop`（任何 `scope`）投递成功后，立刻作废这个会话持有的全部租约、关掉它到浏览器的连接，操作方马上回到 `user`，不等租约过期。主人接手着时 `user_hold` 还在，停止后 `hand_back` 清掉它。
- `take_over`、`hand_back` 写给浏览器会话的 `[browser]` 记录是半订阅（§2.4）：不叫醒 UI Session 的模型，只在它下一次有输入时呈现；Work 会话不收这些记录。
- 让 Agent 继续时先 `hand_back`：先 `resume` 的话，Work 的下一条命令会因为 `user_in_control`（退出码 4）失败。主人写的话在 `resume` 之前 `post`：会话暂停着时输入只排着，恢复后第一个检查点就读到。
- Work 在主人接手时按手册用 `ask_user` 等（Agent 请主人登录、输验证码）：这时只 `post` 会让它接着做，但问题一直开着，`agent_state` 停在 `waiting_answer`，头像一直是“在问你”。所以有问题时回答问题，答案就是 Work 收到的输入，不再另外 `post`。

### 5.3 浏览器会话的任务一次一个

按「＋」交办、在主页“添加一条”、检查登录、加入源站，App 都是往浏览器会话发一条消息（§5.4），发出去就算入队；Agent 收到后起一个 Work 会话去做。Agent Service 保证这些 Work 一次只推进一件。队列在服务端：App 关了照常推进，各台设备看到的是同一个队列。实现在 libopendan 的宿主。

- 标记：浏览器会话的 UI Session 创建时（和加 `browser` 手册同一处，§1），服务端在会话配置的 `extensions.opendan` 里写 `"serial_work": true`。宿主只看这个标记。
- 管的是这个 UI Session 的直接子会话中 `kind = Work`、由本宿主驱动的；更深的子会话照旧。
- 当前任务：没结束、不是因排队而暂停的 Work 里创建最早的一件（开始了没开始都算；主人暂停着的也算，它还没结束）。其余没结束、还没开始、没被暂停的，宿主发一条暂停，来源是 `queue`，不让它开第一轮。
- 没有当前任务时，看开始过的、已结束的 Work 里结束最晚的一件：没有这样一件，或它是 `succeeded`，就恢复因排队而暂停的里创建最早的一件；它是 `failed` 或 `stopped`，**队列停住**，等主人在主页待办里按“继续”。什么也没做就被停止的不算，不让队列停住：没开始就停的（删掉的排队任务），和第一轮推理还没做完就停的（Agent 发现交错了马上收回、重交一件；卡片上 `turns ≥ 1`、`usage.rounds = 0`）。
- `session.work_tree` 里排队中的卡片是 `state: "paused"`、`paused: "queue"`；从没被驱动过的可能是 `queued`。App 两种都显示“排队中”。
- App 一侧：删掉一件排队的，调 `session.stop {sid, scope: "session"}`（从没开始的 Work 也会被驱动到结束成 `stopped`，不开第一轮）。队列停住时的“继续”，对因排队而暂停的里创建最早的一件调 `session.resume {sid}`。主页待办读 `ui.conversation` 的 `session.work_tree`。
- Agent 一侧：这类消息一律起 Work 去做，UI 会话只回一句收到或排队；不用自己等前一件，排队由 Agent Service 做。主人在对话框里直接说的事如果起了 Work，也排进同一个队列。

### 5.4 写给浏览器会话的固定消息

只在主人明确按下时发；App 不会因为打开一个网址、点一个链接而自动请 Agent 或启动浏览器。消息不随界面语言变，`browser` 手册逐字引用第一行；定义在 `src/frame/desktop/src/app/agent-browser/site/messages.ts`。格式：第一行英文固定句，下面 `Name: value` 行（没有值的行省略），主人写的话放在空一行之后，可以多行。每条消息的最后一个 `Name: value` 行都是 `Language: <BCP 47>`，值是界面当前的语言：Agent 的回复，以及由它起的 Work 的标题、待办、进度、通知和报告都用这种语言，提到按钮时用界面上的名字；主人自己写的话是另一种语言，或要求用另一种语言时，以主人的为准（#984）。

| 用途 | 第一行 | 下面的行 |
| --- | --- | --- |
| 办一件事（「＋」的第一项、主页“添加一条”） | `Please do this task in my browser.` | `URL:`、`Title:`（当前网页，没有就省略）；主人写的话 |
| 检查登录身份（主页“登录过的网站”行上的“检查”） | `Please check which account I am signed in with on this website.` | `Site: <host>`、`URL: <这条的 url>`（没有时 `https://<host>/`） |
| 加入源站、新建秘密花园、同意升级、移除来源 | 见 `messages.ts` | 见 `messages.ts` |

- 办一件事：Agent 起一个 Work（带 `browser` 手册）去做，从 `URL` 开始（浏览器已在别处时先打开它）。
- 检查登录身份：Agent 起一个 Work，打开这个网站看一次页面（必要时截图给模型看），用 `agent-browser signin` 报结果（§7.4）；不读不填密码框。Agent 请主人登录、主人交还之后，Agent 重新读页面时也顺带做一次，用同一个命令报。
- “只整理这一页”已删除。

## 6. 配置和目录

`agent.toml` 的 `[loader.browser]`：

| 键 | 默认 | 含义 |
| --- | --- | --- |
| `enabled` | `true` | 关掉后所有 `browser.*`（`status`、浏览记录的 `visits`、`visits_set_enabled`、`visits_clear`，登录过的网站的 `sign_ins`、`sign_in_report`，和 `storage` 除外）回 `browser_unavailable`（`unavailable_code` 是 `disabled`），进程环境里也不设 `OPENDAN_BROWSER_RPC` |
| `idle_stop_secs` | `600` | 没有人看、没有租约，超过这个时间停掉浏览器。停之前把各组标签页的网址存下来，下次启动时重开 |
| `max_tabs` | `12` | 所有组的标签页总数上限。服务端到了上限不再开（`too_many_tabs`）；别处开出来的超出上限的标签页会被立刻关掉 |
| `display` | `auto` | `virtual`：有窗口地跑在虚拟显示器上；`headless`：无头；`auto`：Linux 上是 `virtual`，其他平台是 `headless`（macOS、Windows 的显示器还没做）。`virtual` 而没有 `Xvnc` 时报 `no_display`，不改成无头 |
| `device_scale_factor` | `2` | 虚拟显示器的设备像素比（1–3）：浏览器按它画，页面看到的 `devicePixelRatio` 就是它。手机上要清楚就要 2；节点 CPU 紧时可以设 1 |
| `visits` | `true` | 浏览记录（§7.3）的缺省开关；主人在 App 里改过之后以改的为准 |
| `background_idle_stop_secs` | `60` | 浏览器只是为后台任务（§7.1）启动的、任务跑完后又没有别的事时，过这么久停掉 |

这个节点上没有浏览器可以启动时，模块报“不可用”（`browser.status` 的 `available: false`，浏览记录的四个方法（§7.3）、`sign_ins`、`sign_in_report`（§7.4）和 `storage`（§7.5）照常，其他方法回 `browser_unavailable`），Agent Service 的其他功能照常。分两种，`unavailable_code` 不同（§2.1）：

- 工具目录里没有 `chromium` 启动器（`no_package`）：这个节点没装 ext-core。
- 启动器在，浏览器本体不在（`not_downloaded`）。浏览器（Chrome for Testing）是 ext-core 的在线项 `chromium`：不随包分发，包装好以后由节点从官方地址下载到工具目录的 `online/chromium/`，状态记在旁边的 `online/chromium.json`（`state`：`downloading`、`ready`、`failed`；没有这个文件就是还没下载）。记录是 `ready` 并且目录在才算下载好。第一次用到时请求下载（`browser.ensure`，§2.1；`chromium` 启动器和 `page-render` 经 `buckyos ext-tools ensure ext-core chromium`）；失败后下次再用会再请求，连续失败时节点按间隔答复（min(2^(n−2) 分钟, 30 分钟)，见 [paios容器需求.md](../../app_service/paios容器需求.md) §6.4）。管理员也可以在“设置 > 扩展工具”里提前下载。

两种都是每次调用现查，装好、下载好之后不用重启 Agent Service。

目录：

| 用途 | 容器里 | 原生运行、宿主调试 |
| --- | --- | --- |
| 用户数据、缓存、下载、等着交给页面的上传文件 | `${BUCKYOS_INSTANCE_VOLUME}/browser/{profile,cache,downloads,uploads}` | `<AgentRoot>/.cache/browser/{profile,cache,downloads,uploads}` |
| 各组的标签页 | `<AgentRoot>/state/browser/groups.json` | 同左 |
| 浏览记录和看到的商品、活动（§7.3）、登录过的网站（§7.4） | `<AgentRoot>/state/browser/{visits.jsonl,visits.json,things.jsonl,sign_ins.json}` | 同左 |
| 浏览器本体（ext-core 的在线项，节点上只有一份，各 Agent 共用，只读）和它的下载记录 | `/opt/buckyos/tools/online/chromium/`、`/opt/buckyos/tools/online/chromium.json` | `$BUCKYOS_ROOT/tools/online/chromium/`、`$BUCKYOS_ROOT/tools/online/chromium.json` |

环境变量 `OPENDAN_BROWSER_DIR` 可以指定第一行的位置（入口脚本在容器里设它）。`OPENDAN_CHROMIUM` 可以指定浏览器的可执行文件（调试和测试用）：设了就直接启动它，不看在线项；指的文件不存在，按 `no_package` 报。不设时在工具目录（`$BUCKYOS_ROOT/tools/bin`、`$BUCKYOS_ROOT/bin/agent-tools`）里找 `chromium` 启动器，启动的也是它（启动器再去执行 `online/chromium/` 里的浏览器）；在线项按启动器的位置找：`<启动器所在目录>/../online/chromium{,.json}`。`OPENDAN_AGENT_BROWSER` 同样指定 `agent-browser`（后台任务由它执行，§7.1），不设时在同一组工具目录里找 `agent-browser`；找不到时只有 `browser.background_run` 回 `browser_unavailable`（不带 `unavailable_code`）。

第一行的位置下还有 `chromium.log`：最近一次启动的标准错误，启动失败时它的末尾会进 `unavailable`；以及 `job/`：一次后台任务（§7.1）的临时目录（`args.json`、`result.json`、子进程的 `HOME`（`home/`）和 `TMPDIR`（`tmp/`）），任务结束就删掉。`groups.json` 的格式见 [Agent State Protocol](Agent%20State%20Protocol.md) §1。

进程：

- 虚拟显示器（`display: virtual`）：浏览器启动前服务端起一个 `Xvnc :<n>`（`n` 从 20 起找空闲的，`-geometry` 是默认 1280×800 乘设备像素比，`-dpi` 96 乘设备像素比，`-depth 24`），不开 TCP（`-rfbport -1 -nolisten tcp`），只开一个本地套接字 `/tmp/opendan-display-<n>.rfb`（`-rfbunixmode 0600`，不要密码，`-AcceptSetDesktopSize`）；日志在 `display.log`。浏览器停掉后它也停掉，浏览器崩溃重启时一起重来。`Xvnc` 来自 Agent 的容器镜像（`build_aios`，一个占位包替掉它用不到的 Mesa 和 Perl，见 `design/app_service/paios容器需求.md`）；`OPENDAN_XVNC` 可以指定别的。有显示器时浏览器的参数：`--user-data-dir=<profile> --disk-cache-dir=<cache> --remote-debugging-port=<端口> --no-first-run --no-default-browser-check --disable-dev-shm-usage --no-startup-window --disable-blink-features=CaretBlinking --window-position=0,0 --window-size=<显示器的 CSS 尺寸> --force-device-scale-factor=<设备像素比>`，环境变量 `DISPLAY=:<n>`；不带 `--headless`、`--user-agent`、`--screen-info`。
- 调试端口：服务端先在回环地址上找一个空闲端口给浏览器（`--remote-debugging-port=<端口>`），从浏览器标准错误里的 `DevTools listening on ws://127.0.0.1:<端口>/devtools/browser/<id>` 读到地址（有窗口的浏览器给了端口就不写 `DevToolsActivePort`）；端口被别的进程抢了（`Cannot start http server for devtools`）就换一个再起，最多 4 次。
- 无头时的启动参数：`--headless=new --user-data-dir=<profile> --disk-cache-dir=<cache> --remote-debugging-port=<端口> --no-first-run --no-default-browser-check --disable-dev-shm-usage --no-startup-window --window-size=1280,800 --screen-info={0,0 2560x1440}{2560,0 5120x2880 devicePixelRatio=2} --disable-blink-features=CaretBlinking`。`--screen-info` 给无头浏览器两块屏（尺寸是设备像素）：第一块 2560×1440、像素密度 1，标签页的窗口都开在这里；第二块 CSS 尺寸相同（2560×1440）、像素密度 2，有连接要更密的帧时把标签页的窗口挪过去（`Browser.setWindowBounds` 的 `left` 设 2560，回来设 0），帧就按 2 倍出（§3.2 `pixel_ratio`）。两块屏都比任何窗口大，页面看到的 `screen` 两边一样。有连接看一个标签页时窗口的大小跟着视口（§3.2）。这个参数本身不改变什么：没有窗口在第二块屏时 CPU 和不带它一样，只有 `screen.isExtended` 变成真。最后一个让输入框的光标常亮不闪（闪烁的光标每秒让截屏流出两帧整帧）；它是 Blink 的特性开关，Chromium 159 认、156 不认，换 Chromium 版本时要重跑光标那条真浏览器用例（`browser::screen_tests::real::the_caret_of_a_focused_field_paints_no_frames`）。不带 `--user-agent`：它让 UA-CH（`navigator.userAgentData` 和 `Sec-CH-UA-*` 请求头）的高熵值变空，真浏览器不会这样。无头浏览器的身份改由服务端经 DevTools 给：启动后先在一个单独的浏览上下文里开 `chrome://version`（客户端提示要安全上下文），读出浏览器自己的 UA（`Browser.getVersion`）和 UA-CH（`getHighEntropyValues`），关掉；UA 里的 `HeadlessChrome/` 换成 `Chrome/`，UA-CH 原样。服务端另开一条到浏览器的调试连接，`Target.setAutoAttach {autoAttach: true, waitForDebuggerOnStart: true, flatten: true}`：每个新的页面、跨源 iframe、worker 一出现就停在启动处，服务端给它设上这份身份（页面和 iframe 用 `Emulation.setUserAgentOverride`，worker 用 `Network.setUserAgentOverride`，都带 `userAgentMetadata`），页面和 iframe 再对自己的子目标做同样的自动附着，然后放行（`Runtime.runIfWaitingForDebugger`）。浏览器在 `Target.createTarget` 时就发出页面的第一个请求，来不及设，所以服务端开带网址的标签页时（`browser.open`、重启后恢复的标签页）先开空白页，等它设好身份再去网址。这条连接断开（浏览器停了）身份就随之没了，下次启动重新读。读不出 UA-CH 时只换 UA，UA-CH 为空。同一条连接给每个页面开 WebAuthn 的虚拟环境（`WebAuthn.enable {enableUI: false}`），只放一个什么都答不对的平台验证器（`ctap2`、`internal`、`isUserVerified: false`、`setResponseOverrideBits {isBadUP, isBadUV}`）：页面要通行密钥或建通行密钥时立刻得到 `NotAllowedError`，和用户点了取消一样，网站会换别的验证方式。不这样的话无头浏览器显示不了通行密钥的对话框，请求会一直挂着（Google 登录停在 “Verifying it's you… Complete sign-in using your passkey”）。副作用：`PublicKeyCredential.isUserVerifyingPlatformAuthenticatorAvailable()` 是真（有 Touch ID 或 Windows Hello 的电脑上真浏览器也是真）。Unix 上有效用户是 root 时加 `--no-sandbox`（两种跑法都是）；不是 root 时先不加，因为 `No usable sandbox` 起不来时加上再试一次。调试端口只监听回环地址。下载用 `Browser.setDownloadBehavior {behavior: "allowAndName", downloadPath: <downloads>, eventsEnabled: true}` 指到下载目录。
- 浏览器没有自己的标签页（`--no-startup-window`）：每个标签页都属于某个组。
- 用户数据目录上一次留下的锁（`SingletonLock` 等，记着主机名和进程号，容器每次重建主机名都会变）在启动前删掉；锁指着的进程还在、并且确实是用这个目录起的浏览器时，先把它结束。Windows 的锁不记进程号：启动前结束参数里带 `--user-data-dir=<profile>` 的所有进程（浏览器和它的子进程），最多等 3 秒。
- Chromium 在 `TMPDIR` 下建一个套接字，路径太长（`TMPDIR` 超过约 60 字节）就起不来。Agent Service 自己的 `TMPDIR` 超过 50 字节时，浏览器进程改用 `/tmp`。
- 停止：先发 `Browser.close`，等 5 秒；没退出就给进程组发终止信号，再等 3 秒；最后强杀进程组里剩下的，并回收其中成了 Agent Service 子进程的那些（容器里 Agent Service 是 1 号进程）。Windows 上用 Job Object 结束整棵进程树；这个 Job 设了 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`，句柄只在 Agent Service 手里，Agent Service 被强杀时浏览器跟着结束。
- Chromium 的崩溃处理进程（`chrome_crashpad_handler`，两个）会脱离浏览器的进程组，父进程变成 1 号进程。浏览器启动时带一个环境变量 `OPENDAN_BROWSER_MARK=<每次启动不同的值>`，它启动的进程都继承；服务端在启动后和停止前按这个变量找出不在进程组里的进程，记下进程号和启动时间，停止或崩溃时一并结束、回收。只回收这两类记下来的进程（进程组里的、带标记的），回收前核对启动时间，不会回收别的子进程。
- 崩溃或被杀：把当时的标签页存下来，1 秒后重启并重开，连续崩溃时间隔加倍；连续 5 次起不来就不再自动重启，等下一次 `ensure` / `acquire`。

## 7. 后台任务、页面提示、浏览记录、登录过的网站、存储占用

前三样是 Spider 库（[Spider Library Protocol](<Personal Site Protocol.md>)）和 App 的「＋」用的（浏览记录含看到的商品和活动），后两样是 App 主页用的。

### 7.1 `browser.background_run`

在浏览器的一个后台标签页里跑一段脚本，给需要渲染或需要主人登录态的来源取数用（`site` 命令的 `ctx.browser`）。

```jsonc
// 参数
{ "script_path": "/abs/path/fetch.mjs",   // Agent Service 所在运行环境里的绝对路径，.mjs
  "url": "https://example.com/list",       // 可省略：给了就先在标签页里打开它
  "args": { },                             // 可省略：原样交给脚本，JSON
  "timeout_s": 60 }                        // 1–300，缺省 60：从连接到拿到结果
// 返回
{ "data": <脚本的返回值> }
```

- 脚本的默认导出：`async ({ page, request, save, url, args }) => data`。`page` 是 Playwright 页面（给了 `url` 时已经打开它，否则是空白页）；`request` 是带着浏览器上下文 cookie 的请求对象（`page.context().request`），能不渲染取到就不渲染；`save.image(网址)` 把一张图片取回来变成 `data:` 引用。返回值必须能序列化成 JSON，至多 8 MiB。
- 没给 `url` 时脚本拿到的 `url` 是 `undefined`，没给 `args`（或给的是 `null`）时 `args` 是 `{}`；脚本没有返回值时 `data` 是 `null`。
- 文件（发票、收据、附件）也经返回值带回：`request` 带着登录态取到字节，转成 base64 放进返回值；一张页面要整份留下时用 MHTML（`page.context().newCDPSession(page)` 后 `Page.captureSnapshot {format: "mhtml"}`）。都算在 8 MiB 里，服务端不另开通道（Spider 库的记录文件见 Spider Library Protocol）。
- 页面动作（定位、等待）的默认超时是 `timeout_s` 的三分之一，最长 15 秒，脚本可以逐次另给；页面跳转的超时是 `timeout_s`。这样页面改版、选择器落空时，错误说的是哪一个选择器没等到，而且不用等满整次任务的时间。
- `save.image(网址)`：相对网址按页面地址解析；带着浏览器上下文的 cookie 和 `Referer` 取回；长边缩到 1280 以内，转成 JPEG（质量 0.8，透明处填白），返回 `data:image/jpeg;base64,…`。SVG 原样转成 `data:`，`data:` 网址原样返回。
- 脚本只用给它的这一个标签页。它自己再开的标签页（`page.context().newPage()`）不归 `_job`：会出现在 `default` 组里，任务结束也不会被关掉。要同时取几个地址用 `request`。
- 不取租约，不受用户接手和 Agent 租约的影响：它开自己的标签页，归 `_job` 组（§1 里 `_` 开头的组：不出现在 `status` 里、不落盘、不计入 `max_tabs`），结束就关；它被强行结束时留下的标签页由服务端关掉。归组的规则：从命令启动到它的标签页出现，新出现的没有 opener 的标签页都归 `_job`。新标签页开在单独的窗口里（§2.5）。
- 一个 Agent 的浏览器里同一时刻只跑一个后台任务，后来的排队；任务进行中算浏览器在用，不会被空闲回收；排队的时间不算在 `timeout_s` 里，排队超过 300 秒回 `other`。
- 浏览器没在运行就启动它。**只为后台任务启动时不重开存下来的标签页**；任务跑完后没有人看、没有租约、没有别的后台任务，过 `background_idle_stop_secs`（缺省 60 秒）就停，不等 `idle_stop_secs`。期间有人来看或 Agent 取了租约，就按平常的规则，并且补开存下来的标签页。
- 这样启动的浏览器在 `browser.status` 里是 `running: true`、`default` 组没有标签页，`groups.json` 保持原样（存着的标签页还在里面）。“有人用”指 `browser.ensure`、`browser.acquire`、屏幕连上（§3.1）、屏幕开标签页：存下来的标签页在它们返回之前补开好。它崩溃后重启时仍然不重开标签页。
- 服务端起 `agent-browser background-run --cdp <cdp_url> --script <文件> --out <结果文件> [--url <网址>] [--args <JSON 文件>] [--timeout <秒>]`（内部子命令，ext-core 1.3.4 起；一期的 `reflow-run` 从这一版起没有了），等它 `timeout_s` 加 10 秒，到时还没结束就连同它启动的进程一起结束。它不调 kRPC，不取租约，`--cdp` 是浏览器自己的 `http://127.0.0.1:<端口>`。`--url` 写成 `--url=<网址>`；`--args` 的文件是 `args` 的 JSON，没给 `args` 时不带这一项；工作目录是 §6 的 `job/`。它成功退出码 0，结果文件是脚本返回值的 JSON（没有返回值时是 `null`）；失败退出码 1，标准错误的最后一行是原因：`agent-browser: background run failed: <原因的第一行>`，脚本抛的错带 `code: "auth"` 时是 `auth: <原因的第一行>`；参数不对退出码 2。
- 这个子进程不继承 Agent Service 的环境。留下的只有 `PATH`、`LANG`、`LC_ALL`、`LC_CTYPE`、`TZ`，外加指到工作目录里的 `HOME`（`home/`）和 `TMPDIR`（`tmp/`）；Windows 上是 `PATH`、`PATHEXT`、`ComSpec`、`SystemRoot`、`SystemDrive`、`windir`、`ProgramData`、`ProgramFiles`、`ProgramFiles(x86)`，外加 `USERPROFILE`、`APPDATA`、`LOCALAPPDATA`、`TEMP`、`TMP`。所以服务的会话令牌（`BUCKYOS_APPCLIENT_SESSION_TOKEN` 等）和 `OPENDAN_BROWSER_RPC` 到不了脚本手里。它仍以 Agent Service 的系统身份运行。
- 调用是同步的：排队加运行最长约 10 分钟，调用方的请求超时要留够。调用方中途断开，任务照常跑完、关掉标签页，结果丢弃。
- 错误：脚本抛错、超时回 `other`，`message` 是它标准错误的最后一行；脚本抛的错带 `code: "auth"`（`throw Object.assign(new Error(…), { code: "auth" })`）时，`message` 以 `auth: ` 开头，调用方据此当作需要登录。到 `timeout_s` 加 10 秒被结束时 `message` 是 `the script did not end within <秒数> seconds and was ended`；返回值超过 8 MiB、排队超时也是 `other`。`script_path` 不是绝对路径、不存在或不是 `.mjs` 回 `invalid_argument`，`timeout_s` 不是 1–300 的整数也是；参数在看浏览器之前检查。浏览器不可用回 `browser_unavailable`；节点上没有 `agent-browser`（§6）也是，不带 `unavailable_code`。

### 7.2 `browser.page_hint`

主人按「＋」时，App 用它决定列表里哪一项在前（§5.2）。不用模型：服务端在当前标签页里数一下。

返回 `{ "hint": "reading" | "task" | "unknown", "url", "title" }`：

| `hint` | 条件（按顺序取第一个成立的） |
| --- | --- |
| `task` | 页面上有可见的密码框；或可见的表单字段（`input`（除 hidden、submit、button、search）、`select`、`textarea`）不少于 3 个 |
| `reading` | 有 `article` 元素、`og:type` 是 `article`、或 `application/ld+json` 里有 `Article` / `NewsArticle` / `BlogPosting`；或正文文字不少于 1500 个字符且链接文字不到一半 |
| `unknown` | 其他；浏览器没在运行、没有当前标签页时也是它（`url`、`title` 为 `null`） |

不启动浏览器，不取租约，不改页面。

- 看的是 `default` 组的当前标签页，在页面里求值一次，只读。`url`、`title` 是页面自己的（`location.href`、`document.title`）。页面 5 秒内没有回应（开着 JS 弹框）或求值失败时是 `unknown`，`url`、`title` 取标签页记着的。
- “可见”按 `checkVisibility({ visibilityProperty: true })`：`display: none`、`visibility: hidden` 和它们里面的不算。`input` 的类型按浏览器归一化之后的 `type` 判断。
- `og:type` 取 `meta[property="og:type"]` 的 `content`，去掉两端空白、不分大小写。`application/ld+json` 看每一块的顶层对象、顶层数组的各项和它们的 `@graph` 各项的 `@type`（可以是数组）；不是 JSON 的块跳过。
- 正文文字是 `document.body.innerText` 去掉空白之后的字符数；链接文字是各个 `a` 元素的 `innerText` 同样算出来的和。
- 模块不可用时（§6）和其他方法一样回 `browser_unavailable`。

### 7.3 浏览记录

主人操作浏览器期间看过的网址，给维护 Spider 库的 Agent 了解主人还在读什么。

- 只在这些都成立时累计：有人在看屏幕；操作方是 `user`；不在密码交接期间（`handover.reason` 是 `password`，直到交还）；标签页不属于 `_` 开头的组；网址是 `http(s)`。
- 网址去掉查询串和片段后合并；记录是 `{ "url", "title", "first_at_ms", "last_at_ms", "dwell_ms", "count" }`：`dwell_ms` 是它作为当前标签页被看着的累计时间，`count` 是到达它的次数。
- 存在 `<AgentRoot>/state/browser/visits.jsonl`，一行一条（合并后的），保留 90 天、至多 5000 条；开关存在同目录的 `visits.json`（`{ "enabled" }`），没有这个文件时取 `[loader.browser] visits`。
- `browser.visits {since_ms?}` 返回 `{ "enabled", "visits": [...] }`，按 `last_at_ms` 从新到旧，至多 500 条。`browser.visits` 只有 owner 和这个 Agent 自己能调，主人名下别的 Agent 不论权限都被拒（§2.2）；`browser.visits_set_enabled {enabled}`、`browser.visits_clear {}` 只有 owner 能调。关掉后不再记，已有的留着直到清除。
- 被记的是 `default` 组的当前标签页；“有人在看屏幕”指有屏幕连接（§3.1）。网址一变就按当时的条件判断；操作方、接手、有人来看或离开、换当前标签页这些变化最迟在下一次整理（1 秒）时生效。
- `url` 是 WHATWG 序列化之后去掉查询串、片段、用户名和密码的地址（§5.1 的规范化再去掉查询串）；超过 2048 个字符的不记。查询串和片段不落盘。
- `count`：被看着的页面换成这个地址时加一。同一个地址只换了查询串或片段不算；从别的地址、别的标签页回来，或者条件重新成立（交还之后、有人重新来看）算。`first_at_ms` 是第一次到达的时间，`last_at_ms` 是最后一次被看着的时间。`dwell_ms` 两次判断之间至多算 30 秒（时钟跳变、服务停顿不算成阅读）。
- `title` 是这个地址最近一次读到的标题，至多 300 个字符，可以是空串。页面没有自己的标题时浏览器拿地址（连同查询串）当标题，这样的标题不记；所以带查询串或片段的网址，标题读起来就是它的地址时留空。页面自己的标题原样记，网站把搜索词写进标题时它会在里面。
- 文件每 30 秒有变化才重写，服务退出、改开关时也写；保留期按 `last_at_ms` 算，超过 5000 条时去掉最久没看的。`visits_clear` 删掉 `visits.jsonl`，开关不变。`since_ms` 给了就只返回 `last_at_ms` 不早于它的。
- 这几个方法不需要浏览器：模块关着（`enabled = false`）、节点上没有浏览器时照常。`[loader.browser] enabled = false` 时自然没有新的记录。

**看到的商品和活动**（`browser.things`）。同样的条件、同一个开关下，被记的页面上有 schema.org `Product` / `Event` 的 JSON-LD 时，把这几个节点记下来，给 Spider 库做成记录（`site things`，Spider Library Protocol 的 `_found`，`section: page`）。没有 JSON-LD 的页面不记。

- 当前标签页到达一个地址后，服务端在下一次整理时对它求值一段固定脚本（`Runtime.evaluate`，只读，5 秒内没答复就算了），不阻塞整理；什么都没读到的页面再问两次（页面的脚本晚些才写 JSON-LD），之后到再次到达这个地址才问。脚本取顶层、数组、`@graph`、`mainEntity` 里类型是 `Product`、`ProductModel`、`IndividualProduct`、`ProductGroup`、`Event` 和各种 `*Event`、`Festival`、`Hackathon`、`CourseInstance` 的节点，不进列表的条目（`itemListElement`：那是列表页摆出来的，不是主人在看的）；答复时标签页已经换了地址就丢掉。
- 记录是 `{ "url", "title", "lang"?, "site_name"?, "at_ms", "nodes" }`：`url` 同浏览记录（不含查询串和片段）；`lang` 是页面的 `lang`，`site_name` 是 `og:site_name`，`title` 至多 300 个字符；`nodes` 按页面里的顺序，合起来至多 64 KiB，放不下的丢掉。同一个地址只留最新的一条。
- 存在 `<AgentRoot>/state/browser/things.jsonl`，一行一条，有新的就重写；保留 90 天、至多 2000 条。`browser.things {since_ms?}` 返回 `{ "enabled", "things": [...] }`，按 `at_ms` 从旧到新，只要比 `since_ms` 晚的，至多 500 条（多了留最新的）；谁能调同 `browser.visits`。`visits_clear` 一起删掉 `things.jsonl`。节点里可能有页面写进去的任何东西，读的一方按数据对待。

### 7.4 登录过的网站

Agent 用了主人哪些网站的登录。登录总是主人在这个浏览器里做的，Agent 不读也不填密码框；服务端按固定规则认出一次登录，记成**待定**（`pending`），Agent 看过页面后报告登录成没成、登录的是谁。

记录在 `<AgentRoot>/state/browser/sign_ins.json`，`{ "sign_ins": [ … ] }`，一条：

```jsonc
{ "host": "accounts.example.com",   // 小写的主机名，不带端口和末尾的点
  "state": "pending",                 // pending | signed_in | signed_out
  "account": null,                    // Agent 读到的账号（网站上显示的名字或地址），至多 200 个字符
  "signed_in_at_ms": 1796270190075,   // 认出这次登录的时间
  "checked_at_ms": null,              // 最近一次身份检查的时间
  "via": "form",                      // form | handover | check
  "url": "https://accounts.example.com/home" }  // 认出时标签页显示的网页（http(s) 的才记，没有是 null），检查在这里看：很多网站的首页不显示账号
```

**认出登录**。和主流浏览器决定弹“记住密码”是同一个时机。Chromium 自己的这个信号 DevTools 拿不到（协议里没有密码管理的事件或命令），所以服务端自己判：

- 页面脚本（§3.4 注入每个文档的那段，在自己的隔离环境里）看到一次“发送”：一个表单提交了，或按了一个按钮（`button`、`input[type=submit|image|button]`、`[role=button]`），或在输入框里按了回车；并且它所在的表单（不在表单里时是整个文档或那个影子根）里有一个可见的、有内容的密码框。密码框是 `type=password` 的输入框，以及用户在里面输入过、后来被页面切成明文显示的那个。只看框里有没有内容，不读内容。脚本告诉服务端这个文档的主机名。
- 服务端随后每 0.5 秒看一次这个标签页：在加载就不算数；不在加载时数可见的密码框（页面上的、打开的影子根里的、同源 iframe 里的，加上用户输入过、切成明文还显示着的）。连续 3 秒是 0 → 记这个主机 `pending`，`via: "form"`；标签页关掉了（登录窗口自己关）也记。发送后 30 秒内没走到这一步（密码框一直在，或又回来了）→ 不记。同一个标签页再发送一次就从头看。
- 记的是输入密码的那个文档的主机。跨站登录（在 `accounts.example.com` 输密码，再跳回 `www.example.com`）记前一个，和浏览器存密码时认的一样；跳回的那个网站这样认不出来。
- 服务端自己的组（`_` 开头，§1）里的标签页不记。不同源的 iframe 里的登录表单现在认不出来（页面脚本到不了它们的文档）。
- 接手：Agent 请主人接手（`request_handover`，`reason` 不论）时，服务端记下当前标签页的主机；主人交还（`hand_back` 或 `hand_to_agent`）时，接手期间如果没有按上面认出过登录（扫码、通行密钥、短信验证码），记这个主机 `pending`，`via: "handover"`。交还时还在看的标签页，等它们有了结果再判断。
- 同一个主机再次认出：`signed_in_at_ms` 更新，`state` 回到 `pending`，`account`、`checked_at_ms` 清空。

实测（Chrome for Testing 159，无头）：表单提交后跳到没有密码框的页面、页面内登录（表单藏起再移除）、跨站跳回，都在发送后约 3.5 秒记下；输错密码（跳回带错误的登录页，或页面里藏起一秒后带着错误再显示）、密码被切成明文显示而没登录成，都不记。真实网站 the-internet.herokuapp.com、practicetestautomation.com、saucedemo.com 的对、错两种情况结果相同（3.5–4.2 秒）。

方法（owner 和这个 Agent 自己能调，§2.2；`sign_ins`、`sign_in_report` 不需要浏览器，模块关着也照常）：

- `browser.sign_ins {}` → `{ "sign_ins": [ … ] }`，按 `signed_in_at_ms` 新的在前。
- `browser.sign_in_report { host, signed_in, account? }`：身份检查的结果。`host` 是主机名，或这个网站上的一个 `http(s)` 地址（取它的主机）；不是时回 `invalid_argument`。“这条”先按主机名找，找不到时把两边开头的 `www.` 去掉再比（报 `example.com` 对上 `www.example.com` 那条，反过来也一样），记录里的主机名不变。`signed_in: true`：这条（没有就新建，`via: "check"`、`signed_in_at_ms` 是现在）改成 `signed_in`，记 `account`（去掉两端空白；空的当没有）和 `checked_at_ms`。`false`：`pending` 的删掉；`signed_in` 的改成 `signed_out`，`account` 留着，记 `checked_at_ms`；没有这条就什么也不做。返回更新后的那条，删掉了或没有时是 `null`。
- `browser.sign_out_site { host }` → `{ "cookies": n }`：删掉浏览器里这个网站的数据（等同浏览器的“清除网站数据”），再删掉这条记录。
  - cookie：浏览器里域是这个主机、它的上级域（会发给它的）或它的子域的 cookie 全部删掉（`Storage.getCookies` 之后逐个 `Network.deleteCookies`，有分区键的带上）。`n` 是删掉的个数。删上级域的 cookie 会让同一上级域下别的网站也退出登录。
  - 存储：`https://<host>`、`http://<host>`，以及打开着的标签页里这个主机带端口的 origin，各做一次 `Storage.clearDataForOrigin {storageTypes: "all"}`：localStorage、sessionStorage（打开着的标签页里的也清掉）、IndexedDB、Cache Storage、Service Worker 都在内。
  - 这两个命令要在页面的 CDP 会话里发（浏览器级的会话不认 `Network.deleteCookies`，`clearDataForOrigin` 回内部错误）：借一个已附着的标签页，没有就开一个 `_site` 组的空白标签页，用完关掉。浏览器没在运行时为它启动，按后台任务的方式（不重开存下来的标签页，过 `background_idle_stop_secs` 停掉，§7.1）。已打开的页面内存里的登录状态，要刷新后才看得出来。
- `browser.clear_profile` 同时删掉这份记录。
- `agent-browser signin <host> --account "<who>"`（登录着，账号是 `<who>`）、`agent-browser signin <host> --out`（没登录）调 `browser.sign_in_report`（ext-core 1.3.6 起）。不取租约，主人接手着时也能用；两个开关只能给一个，不给或都给是用法错误（退出码 2）。

### 7.5 存储占用

`browser.storage {}` → `{ "profile_bytes", "downloads_bytes", "measured_at_ms" }`：用户数据目录加缓存目录、下载目录（§6）里文件的字节数，不跟符号链接。按需在后台线程里算，结果缓存 60 秒（`measured_at_ms` 是算的时间），`clear_profile` 之后重新算。不启动浏览器，模块关着也照常。owner 和这个 Agent 自己能调（§2.2）。Spider 库的大小由 App 自己从桶里数。
