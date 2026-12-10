# buckyos:// 与 jump：第三方网页拉起用户 Zone TODO

状态：2026-12-09 立项，未实施。等 owner review §3（关键 URL）和 §9（待裁决）。

来源：BuckyOSApp issue #34「buckyos:// 协议的确定」（06-22 起，7 条评论）；BuckyOSApp《BuckyOS 外部调用协议设计》《第三方签名端到端设计》；buckyos《混合 SSO 技术契约》§11；`src/frame/jump/README.md`。

源码基线：buckyos `aafc68a37`、BuckyOSApp `f2a1644e3`、buckyos-websdk `14eb53699`。

涉及仓库：

| 仓库 | 改什么 |
| --- | --- |
| buckyos-websdk | 一张 action 登记表；U1、U2、U3 的构造、解析和互换；`buildJumpUrl` 改路径 |
| buckyos | jump 静态页（路径、设置页、客户端按钮、英文）；Desktop `/sysdlg/saveas` 确认页；control-panel `download.create` 加目录参数和地址限制；文档 |
| BuckyOSApp | 接受 Zone 对话框类 action（选 Zone → 打开确认页）；Android App Link 认领 jump 域名；改写协议文档 |
| 部署 | `jump.buckyos.org` 的 DNS、证书、静态托管、响应头、`assetlinks.json` |

## 0. 要解决的事

owner 在 #34 里的场景：任意第三方网页上有一个“保存到 BuckyOS”按钮。用户点了以后，在**用户自己的 Zone** 上打开一个页面，确认后由 OOD 自己去拉资源，存进用户的 Zone，而不是存到当前电脑。同一套入口还要承载“安装这个 App”，以后还有签名等。

#34 里已经形成、本 TODO 沿用的结论：

- `buckyos://` 是通用入口，具体做什么由 action 决定（glen0125，06-26）。
- 只有浏览器、没装客户端时，经 jump 中转到用户 Zone 上的页面；最终展示的是跑在用户自己 Zone 上的页面（owner，06-26）。
- jump 只回答“去哪个 Zone”，不是授权中心，也不是通用重定向器。它不依赖 SN 账号，Zone 主机名只存在用户浏览器本地；第三方给的主机名只能当候选；打开页面（GET）只展示确认页（owner，07-27 两条）。

本 TODO 和 #34 不一样的地方，理由在 §2：

1. 第三方嵌的是 https jump 链接，不是 `buckyos://`。
2. Zone 对话框类 action 不带 `request_url`、`request_hash`、`nonce`、`expires_at`。
3. jump 的 Zone 来源只保留“用户手填 + 本地记住”，去掉“App/扩展提示 Active DID”和“SN 浏览器会话”两种。

## 1. 现状（按基线核对）

- **App**：三端都注册了 `buckyos` scheme（`tauri.conf.json` 的 deep-link、Android intent-filter、iOS URL Types）。[deeplink.rs:21](../../BuckyOSApp/src-tauri/src/deeplink.rs#L21) 只收 `buckyos://` 开头、不超过 4096 字节的链接；前端 [openUrl.ts:26-28](../../BuckyOSApp/src/features/content/openUrl.ts#L26-L28) 只认 `app.open`，且 `zone` 必须在客户端名单里。没有 App Links / Universal Links（`appLink: false`），也没有扫码功能。
- **协议文档**：[《外部调用协议》](../../BuckyOSApp/doc/BuckyOS外部调用协议设计.md) §2.3 规定除导航类外都必须带 `request_url` + `request_hash`；§9 的第一个 action 是 `sign.payload`，没有实现；§6.2 另起了 `link.buckyos.org` 作 App Link 域名。
- **签名文档**：[《第三方签名端到端设计》](../../BuckyOSApp/doc/第三方签名端到端设计.md) 用 `buckyos://sign?request_id=…`、第三方自建 relay（§9）、自定义 JSON 二维码（§5.3），和协议文档是两套写法。
- **jump**：
  - [jump-core.js](../src/frame/jump/jump-core.js) 只登记了 `app_installer → /sysdlg/app_installer`，jump 路径和 Zone 路径相同。
  - 参数在 fragment 里，跳转时只去掉 `zone`（[jump-core.js:37](../src/frame/jump/jump-core.js#L37)）。
  - 勾了 `auto_jump` 就直接 `location.replace`（[jump-core.js:87](../src/frame/jump/jump-core.js#L87)），没有改回来的入口。
  - 根路径显示“不支持的操作”；界面只有中文。
- **websdk**：[hybrid_sso.ts:233-240](../../buckyos-websdk/src/hybrid_sso.ts#L233-L240) 有一份和 jump 手工同步的 `JUMP_ACTION_PATHS`，还有 `buildJumpUrl`；`buckyos/open-app` 里有 `parseBuckyosUrl`、`formatAppOpenUrl`。buckyos、BuckyOSApp、官网都没有调用 `buildJumpUrl`。
- **域名**：
  - 默认值 `https://jump.buckyos.org` 没有 DNS 记录，按默认值生成的 jump 链接现在都打不开。
  - `buckyos.org` 本身解析到企业版 Zone 那台机器（54.193.237.127，DNS 在 GoDaddy）。
  - issue 里写的 `jump.buckyos.ai` 只是落进 `*.buckyos.ai` 的通配解析，返回 403。
- **Zone 侧**：`/sysdlg/app_installer` 已有；未登录时经 `/login?redirect_url=` 回到原页，GET 只展示（契约 §11）。它严格校验参数，遇到不认识的参数报 `unknown_parameter`（[AppInstaller.tsx:74-76](../src/frame/desktop/src/sysdlg/AppInstaller.tsx#L74-L76)）。没有 saveas 页面。
- **下载**：control-panel 的 `download.create` 收 `url`、`filename`、`idempotency_key`，固定存到 `/home/<user>/Downloads`，作为 `download/v1` 任务执行。它只校验 http/https（[download_mgr.rs:583-588](../src/frame/control_panel/src/download_mgr.rs#L583-L588)），不拦环回和内网地址。
- **Cookie 与站点**：
  - Zone 会话 Cookie 是 `Path=/; SameSite=Lax`，不带 `Domain`，只对本主机有效。
  - `web3.buckyos.ai` 不在 Public Suffix List 上，所以 `alice.web3.buckyos.ai` 和 `bob.web3.buckyos.ai` 在浏览器看来是同一个站点。
- **桌面入口**：`sys.<zone>` 是每个 Zone 保留的桌面入口（`app_schema.rs` 保留 `_`、`www`、`sys`）。企业版 Zone `buckyos.ai` 的根域给了官网，桌面在 `sys.buckyos.ai`。

## 2. 方案

### 2.1 三种 URL、一张登记表

```text
第三方网页 ──<a href=U1>──┬─ 手机装了 App：系统按 App Link 直接交给 App ──────┐
                          └─ 其他情况：浏览器打开 jump 页                        │
                                 ├─ “用 BuckyOS 客户端打开” → U2 ───────────────┤
                                 └─ 选 Zone → 浏览器打开 U3                      │
                                                                                ▼
                                                 App：选 Zone → 在客户端窗口打开 U3

U3 = 用户 Zone 上的确认页：打开只展示，用户确认后才执行
```

- **U1**：第三方嵌的 https 链接，由 jump 承接。
- **U2**：`buckyos://` 调用。只在 jump → App、App Link → App 之间使用，第三方不直接写。
- **U3**：用户 Zone 上的确认页。
- U1 和 U2 是同一个调用的两种写法，可以机械互换（§3）。
- 哪些 action 存在、属于哪一类、对应哪个 Zone 页面、收哪些参数，只在一张登记表里写（§4）。

### 2.2 为什么第三方嵌 https 而不是 `buckyos://`

- 一个普通 `<a>` 就能用：不加载脚本，也不用猜 App 装没装。猜只能靠 blur/visibilitychange 加超时；用户在“是否打开”对话框点了取消，或者客户端启动慢，都会猜错。
- 微信这类内置浏览器会拦自定义 scheme，https 都能打开，也可以直接做成二维码。
- 手机上 App 认领 jump 域名以后，装了 App 的用户点链接直接进 App，没装就打开 jump 页。iOS 上 Universal Link 由用户点击真实链接触发最稳，这也是让第三方用 `<a>` 的原因。
- 桌面上由 jump 页发出 `buckyos://`。Chrome 的“始终允许打开此类链接”是按发起页面的来源记的：都从 jump 发出，用户只需允许一次；从各个第三方站点直接发，每个站点都要问一次。
- `buckyos://` 失败时自己没有退路，第三方实际上离不开 jump。jump 是纯静态页，任何人都能自建同样的页面。

### 2.3 action 分两类

| 类 | 例子 | 在哪执行 | 参数 | 防护 |
| --- | --- | --- | --- | --- |
| Zone 对话框 | `app.install`、`file.saveas` | 用户 Zone 上的确认页（U3） | 直接放在 URL 里 | 确认页本身：打开只展示，用户确认后才发执行请求；参数按登记表严格校验 |
| 客户端本地 | `app.open`（已有）、`sign.*`（预留） | 客户端 | `app.open` 直接带参数；`sign.*` 用 request object | `sign.*` 用 `request_url` + `request_hash` + `nonce` + `expires_at`（协议文档 §3） |

- Zone 对话框类被重放，后果只是再打开一次确认页，所以不需要 nonce 和过期时间。
- 第三方要能一行 HTML 接入，就不能要求它在服务端托管 request object。
- 协议文档 §2.5 的“导航类”扩成“Zone 对话框类 + 导航类”；§2.3 的必填规则只对客户端本地类里的非导航 action 适用。

## 3. 关键 URL

### U1 第三方入口（jump 链接）

```text
https://jump.buckyos.org/go/<action>#v=1&<参数>
```

例：

```text
https://jump.buckyos.org/go/file.saveas#v=1&url=https%3A%2F%2Fcdn.example.com%2Fa.mp4&name=a.mp4&page_url=https%3A%2F%2Fexample.com%2Fwatch%2F123
https://jump.buckyos.org/go/app.install#v=1&identifier=<应用标识>&ref=<来源说明>
```

规则：

- `<action>` 必须在登记表（§4）里，且属于 Zone 对话框类；否则显示“不支持的操作”。
- 参数只放在 fragment 里，不进 jump 的 HTTP 请求和访问日志。fragment 对 jump 页的脚本可见，不能放凭据。
- 加 `/go/` 前缀，是为了让 App Link 能按前缀认领（Android 的 intent-filter 不支持排除路径）；根路径和静态资源不会被认领（Q2）。
- 第三方用 websdk 的 `buildJumpUrl(action, params)` 生成，或照文档手写。
- jump 域名可以按 Zone 设置覆盖（`system/sso/settings.jump_base_url`，供 Zone 里的应用生成链接时用）。但 App Link 只认官方域名，自建的 jump 只走浏览器。

保留参数（action 自己的参数不能用这些名字）：

| 参数 | 含义 |
| --- | --- |
| `v` | 调用格式版本，现在是 `1` |
| `zone` | 第三方建议的 Zone 主机名。只作为候选显示，不覆盖本地记住的 Zone，也不触发自动跳转 |
| `choose` | `choose=1`：即使记住了“直接前往”，这次也显示选择页。Zone 确认页上的“换一个 Zone”用它 |

### U2 客户端调用（`buckyos://`）

```text
buckyos://<action>?v=1&<参数>
```

- **Zone 对话框类**：参数和 U1 完全一样，`zone` 同样只是候选。
- **`app.open`**（已有，不改）：`buckyos://app.open?v=1&zone=<Zone 主机>&app=<app_id>&path=…&window=…`。这里的 `zone` 是必填的目标，不在客户端名单里就拒绝。
- **`sign.payload`**（预留，本期不实现）：`buckyos://sign.payload?v=1&request_url=<https>&request_hash=sha256-<base64url>&source=<origin>`，规则按协议文档 §3。
- 整个 URL 不超过 8192 字节。`deeplink.rs` 现在是 4096，改成和协议文档一致。

### U1 ↔ U2 互换

```text
U1 → U2：把 "https://jump.buckyos.org/go/" 换成 "buckyos://"，把 "#" 换成 "?"
U2 → U1：反过来
```

- 参数串原样保留，不重新编码。
- App 收到 App Link（U1）时先换成 U2，再走同一条处理路径；jump 页“用 BuckyOS 客户端打开”按钮发出的也是这样换出来的 U2。
- 这两个函数放在 websdk，App 和 jump 不各写一份。

### U3 Zone 确认页

```text
https://<Zone 主机>/sysdlg/<对话框>?<action 参数>
```

例：

```text
https://alice.web3.buckyos.ai/sysdlg/saveas?url=https%3A%2F%2Fcdn.example.com%2Fa.mp4&name=a.mp4&page_url=https%3A%2F%2Fexample.com%2Fwatch%2F123
```

- jump 和 App 生成 U3 时去掉保留参数 `v`、`zone`、`choose`，其余参数原样放进 query。现在 jump 只去掉了 `zone`，带上的 `v` 会让 `/sysdlg/app_installer` 报 `unknown_parameter`。
- `<Zone 主机>` 是用户平时打开 BuckyOS 桌面用的地址，jump 页上就这么问。普通 Zone 填 Zone 根域；根域不是桌面的 Zone（例如企业版 `buckyos.ai`）填 `sys.<zone>`。jump 不自动加 `sys.`（Q4）。
- Zone 页面按登记表严格校验参数；未登录先登录，再回到原页；打开只展示，执行走用户确认后的 kRPC 调用，不提供 GET 执行入口。
- 确认页上放“换一个 Zone”：链到 U1 并加上 `choose=1`（把当前 query 换回 fragment）。

### U4 jump 设置页

```text
https://jump.buckyos.org/
```

- 显示本浏览器记住的 Zone 和“以后直接……”的选择，可以修改、清除。现在这个路径显示“不支持的操作”。
- 本地偏好改为 `localStorage["buckyos.jump"] = { current_zone_hostname, then }`。`then` 取 `"ask"`、`"browser"` 或 `"client"`，分别是每次询问、直接在浏览器前往 Zone、直接用客户端打开。jump 还没部署过，不用兼容旧的 `auto_jump`。
- `then = "client"` 时，jump 发出 U2 后页面不关，保留“没反应？在浏览器中前往 Zone”和“改设置”，因为客户端可能已经卸载。

### U5 App Link 声明（jump 域名上的静态文件）

```text
https://jump.buckyos.org/.well-known/assetlinks.json              Android，本期
https://jump.buckyos.org/.well-known/apple-app-site-association   iOS，等 iOS 排期
```

- 只认领 `/go/` 前缀。
- `assetlinks.json` 写包名 `com.buckyos.buckyosapp` 和发布签名证书的 SHA-256 指纹；开发版的指纹也可以一起写进去。
- 两个文件都要返回 `Content-Type: application/json`，不能重定向。
- 在 App 里打开 U1 会被系统送回 App 自己，形成循环。所以 App 不在内部打开 U1（例如 App 里还没有 Zone 时，不提供“在浏览器继续”）。

### U6 二维码

- 二维码内容就是 U1，不另定 JSON 格式。签名文档 §5.3 的 `{"protocol":"buckyos.sign",…}` 由此取代。
- 手机用系统相机扫：装了 App 就按 App Link 进 App，没装就打开 jump。App 本期不需要自己的扫码功能。
- jump 页在桌面上是否显示“用手机继续”的二维码，见 Q6。

### 编码与长度

- 参数一律用 `URLSearchParams` 编码和解析（空格编码成 `+`），各处一致。
- 每个参数只能出现一次。
- 整个 U1、U2 不超过 8192 字节；单个参数的上限写在登记表里。

## 4. 登记表（第一期）

登记表的唯一来源放在 websdk（新模块，例如 `buckyos/invoke`），jump、App、Desktop 都用它。jump 保持无构建步骤，用一份拷贝，由测试对照 websdk 的用例文件，保证两边不分叉。

| action | 类 | U3 路径 | 参数 | 说明 |
| --- | --- | --- | --- | --- |
| `app.install` | Zone 对话框 | `/sysdlg/app_installer` | `identifier`（必填）、`ref` | 原 jump 的 `app_installer`。`options`（目标节点、安装参数）和 `task_id` 是 Zone 内部用的，不对第三方开放；Zone 内部调用照旧 |
| `file.saveas` | Zone 对话框 | `/sysdlg/saveas`（新） | `url`（必填，http/https，≤ 4096 字节）、`name`（建议的文件名）、`page_url`（来源页，http/https） | 见 §5.3 |
| `app.open` | 客户端本地（导航） | — | 见 U2 | 已有，不经过 jump |
| `sign.payload` | 客户端本地 | — | 见 U2 | 预留，本期不实现 |

action 命名沿用协议文档：点分，只用小写字母、数字和连字符，不能有下划线。所以 `app_installer` 改名为 `app.install`。

## 5. 各端行为

### 5.1 jump 页（buckyos `src/frame/jump`）

1. 路径是 `/go/<action>`；action 不在表里，显示“不支持的操作”。
2. 本地记住了 Zone、`then` 不是 `ask`、fragment 里也没有 `choose=1` 时，按 `then` 直接走。
3. 其他情况显示：
   - Zone 主机名输入框，预填记住的值；第三方给的 `zone` 只显示为“来源页面建议”，用户点了才填入；
   - “在浏览器中前往”和“用 BuckyOS 客户端打开”两个按钮；
   - “以后直接这样做”勾选框；
   - “还没有 BuckyOS？”，链到官网下载页。
4. 主机名只接受裸 hostname（沿用现有的 `normalizeZoneHostname`），跳转固定用 `https://`。
5. 页面至少有英文，按浏览器语言选中文或英文。
6. 不加载第三方脚本。部署时按 README 设置响应头：CSP（含 `frame-ancestors 'none'`）、`Referrer-Policy: no-referrer`、`Cache-Control: no-store`、`X-Content-Type-Options: nosniff`。

### 5.2 App（BuckyOSApp）

1. `deeplink.rs` 同时接受 `buckyos://` 和 `https://jump.buckyos.org/go/`（后者先换成 U2），长度上限改为 8192 字节。
2. 前端按登记表分发。`app.open` 照旧；Zone 对话框类按客户端名单选 Zone：
   - 只有一个 Zone：直接用；
   - 有多个：弹出选择，`zone` 候选在名单里就预选它；
   - 没有 Zone：提示先添加 Zone，不打开 U1（会循环回 App）。
3. 选定后生成 U3，按客户端现有的“名单内 Zone 页面”规则在客户端窗口里打开。客户端会自动登录 Zone，用户看不到登录页。
4. Android：在 `tauri.conf.json` 的 deep-link 里加 `https://jump.buckyos.org` 的 App Link（`appLink: true`，路径前缀 `/go/`）。iOS 等排期后再加 Associated Domains。

### 5.3 Zone（buckyos）

**`/sysdlg/saveas` 确认页（Desktop）**

- 主信息是 OOD 实际要去访问的地址：用大字显示资源 URL 的主机，完整 URL 可以展开。
- 文件名预填 `name` 或从 URL 推出，可以改。
- 保存位置默认 `Downloads`，可以用系统文件选择器（`mode: 'folder'`，要求可写）换到别的目录。
- `page_url` 显示为“来源页面（对方提供，未验证）”。jump 设了 `no-referrer`，确认页拿不到可信的来源。
- 资源主机是私网地址（家里的 NAS、路由器等）时给醒目提示，不拒绝。
- 用户确认后调 `download.create` 并显示进度；完成后给“在文件中打开”和“返回来源页面”（用户点击才离开）。
- 第一期只支持直链。只给了视频页地址的流媒体不支持：下载到的不是媒体文件时如实显示，不做提取器。

**`download.create`（control-panel）**

- 新增可选参数 `dir`（目标目录）。第一期限定在调用者自己的 home 下，缺省仍是 `Downloads`。
- 加地址限制，对所有调用生效：拒绝环回、未指定地址、链路本地（含 `169.254.169.254`、`fe80::/10`）和 OOD 自己的地址；私网段放行。
- 在 HTTP 客户端的 DNS 解析钩子里按解析结果过滤。这样每次重定向和实际连接用的都是检查过的地址，DNS rebinding 也一并挡住。URL 里直接写 IP 的情况单独检查。

### 5.4 websdk

- 新模块 `buckyos/invoke`，包含：
  - 登记表；
  - `buildJumpUrl(action, params)`：新路径 `/go/<action>`，自动加 `v=1`；
  - `formatInvokeUrl`、`parseInvokeUrl`（从 `parseBuckyosUrl` 推广）；
  - `jumpToInvoke` / `invokeToJump`；
  - `zoneDialogUrl(host, action, params)`：生成 U3。
- `hybrid_sso.ts` 里的 `JUMP_ACTION_PATHS`、`buildJumpUrl` 改为从新模块转出。目前没有调用方，直接改，不保留旧路径。
- 用例文件 `tests/invoke_vectors.json`，jump 和 App 都跑。

## 6. 任务

### buckyos-websdk

- W1 `buckyos/invoke` 模块和用例文件（§5.4）。
- W2 `hybrid_sso.ts` 改为转出；SDK.md 加“第三方接入”一节，给一段可直接复制的 `<a>` 示例。

### buckyos

- J1 jump：`/go/<action>` 路径、去掉保留参数、`then` 偏好、`choose=1`、根路径设置页、“用 BuckyOS 客户端打开”、英文。
- J2 jump：登记表拷贝和对照用例的测试；更新 README。
- J3 jump 部署用的静态文件：`/.well-known/assetlinks.json`；每个 `/go/<action>` 放一份 `index.html`，或由托管方把 `/go/*` 都回落到 `index.html`。
- Z1 Desktop `/sysdlg/saveas` 确认页和路由（§5.3），各语言文案（Desktop 现有 10 种）。
- Z2 `/sysdlg/app_installer` 和 `/sysdlg/saveas` 加“换一个 Zone”。
- Z3 `download.create` 加 `dir` 和地址限制（§5.3）。
- D1 文档：混合 SSO 契约 §11 改成本 TODO 的 U1、U3；`design/key url.md` 里 `buckyos://` 那一行补上 U1。

### BuckyOSApp

- A1 `deeplink.rs` 接受 jump 的 App Link，长度上限 8192。
- A2 前端按登记表分发 Zone 对话框类：选 Zone、打开 U3。
- A3 Android App Link 配置。
- A4 改写协议文档：
  - §2.3、§2.5 按本 TODO §2.3 的两类重写；
  - §5 的 SDK 通道改成 U1；
  - §6.2 的 `link.buckyos.org` 改成 jump 域名；
  - 删掉 `intent` 和第三方自定义 action（`x.*`）；
  - `sign.payload` 标为预留。

### 部署

- P1 `jump.buckyos.org` 的 DNS、证书、静态托管和响应头（Q3）。
- P2 拿到 Android 发布签名证书的指纹，写进 `assetlinks.json`。

## 7. 验收

| 环境 | app.install | file.saveas |
| --- | --- | --- |
| 桌面 Chrome，没装客户端 | jump 选 Zone → 浏览器里的 Zone 确认页 → 安装 | 同左，文件出现在 Downloads |
| 桌面 Chrome，装了客户端 | jump → “用 BuckyOS 客户端打开” → 客户端窗口里的确认页；第二次起直接用客户端打开 | 同左 |
| Android Chrome，装了 App | 点链接直接进 App，不经过 jump | 同左 |
| Android Chrome，没装 App | jump → 浏览器里的 Zone 确认页 | 同左 |
| 微信内置浏览器 | jump 能打开；客户端按钮被拦时提示到浏览器打开 | 同左 |
| 系统相机扫 U1 二维码（Android，装了 App） | 进 App | 进 App |

另外要验：

- 第三方带 `zone=<别人的 Zone>`：不自动跳转，只显示为候选。
- 偏好是“直接在浏览器前往”时带 `choose=1`：显示选择页。
- 未登录：先登录，再回到确认页。
- 确认页刷新或重复打开：不会重复执行。
- `url` 指向 `127.0.0.1`、`169.254.169.254`、OOD 自己的地址，或重定向到这些地址：`download.create` 拒绝。
- 主机名输入 `https://x`、`x:443`、`user@x`、`x/path`：拒绝。

## 8. 不做（以及不加的机制）

- 不给 Zone 对话框类加 nonce、过期时间和 request object：重放只是再打开一次确认页。
- jump 不接 SN 会话，也不接 App/扩展提供的 Active DID。装了 App 的路径根本不经过 jump 的选择页；接 SN 会话会让 jump 不再是静态页，也和“用户尽量少依赖 SN”相反。
- 不做浏览器扩展：桌面客户端已经常驻并注册了 scheme。
- 不做 `intent` 兜底 action，也不做第三方自定义 action（`x.*`、反向域名）。
- 不把结果回传给第三方（callback）：saveas、app.install 的结果，用户在自己的 Zone 里看到。
- 不做流媒体提取（yt-dlp 一类），也不支持需要登录 Cookie 的资源。
- 不实现 `sign.payload`。签名和 #30（根密钥签名）一起另立 TODO；本 TODO 只定它的 U1、U2 和二维码写法。
- 不在第三方页面里用 iframe 嵌 Zone 页面：Zone 会话 Cookie 只对本主机有效、`SameSite=Lax`，iframe 里带不上登录；确认页也要防点击劫持。

## 9. 待 owner 裁决

| # | 问题 | 建议 | owner 答复 |
| --- | --- | --- | --- |
| Q1 | 第三方嵌什么 | https jump 链接（U1）；`buckyos://` 只在 jump、App Link 和 App 之间用（§2.2） | |
| Q2 | jump 路径 | `/go/<action>`：action 名和 `buckyos://` 一样，U1、U2 可以机械互换。另一种是沿用现在的“jump 路径 = Zone 路径”（`/sysdlg/app_installer`），App Link 也能按 `/sysdlg/` 认领，但 action 名和 `buckyos://` 对不上，要多维护一张名字映射 | |
| Q3 | jump 域名和托管 | 用 `jump.buckyos.org`：它和所有用户 Zone 都不是同一个站点；`buckyos.org` 已解析到企业版 Zone 那台机器，加一条记录即可。托管有两种：(a) 企业版 Zone 上的静态站点；(b) 支持自定义响应头的静态托管服务。我没核实 Zone 网关能不能给静态站点加这些响应头，能的话选 (a) | |
| Q4 | 根域不是桌面的 Zone | 让用户填自己打开桌面用的地址（`sys.<zone>`），jump 不自动加 `sys.`。另一种是 jump 一律跳到 `sys.<zone>`，但这样用户在根域的登录还要再交接一次，而普通 Zone 的根域本来就是桌面 | |
| Q5 | saveas 的保存位置 | 默认 `Downloads`，确认页上可以换目录 | |
| Q6 | jump 页在桌面上是否显示“用手机继续”的二维码 | 本期不做，等签名需要扫码时一起做（二维码要自带生成库） | |
| Q7 | `download.create` 的地址限制范围 | 对所有调用生效，不只 saveas：拒绝环回、链路本地和 OOD 自己的地址；私网放行，并在 saveas 确认页提示 | |
| Q8 | 是否申请把 `web3.buckyos.ai` 加进 Public Suffix List | 申请。加入后各用户 Zone 互为不同站点，#34 里担心的 SameSite 防护失效从根上解决；代价是不能再在 `web3.buckyos.ai` 上设共享 Cookie（本来也不该设）。收录加上浏览器更新要几个月，不阻塞本 TODO | |

## 10. 顺带发现，不在本 TODO

- 混合 SSO 契约 §11 写着“jump 页面（静态）不在本仓库”，实际已经在 `src/frame/jump`。
- websdk 的 `OpenAppRequest.zone` 是 Zone DID，`buckyos://app.open` 里的 `zone` 是主机名，同名不同义，要在协议文档里写清楚。
- 企业版 Zone 的网关分流（`post_gateway.yaml`）没有把 `/sysdlg` 交给 control-panel，`https://buckyos.ai/sysdlg/...` 会落到官网。Q4 如果选“填 `sys.` 地址”，这里就不用改。
