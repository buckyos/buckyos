# `buckyos://` 与 jump 设计 TODO

2026-12-09 立项，2026-12-11 按 §9 答复更新。三个仓库已按 §6 实现。Q2、Q4 按建议落地，保留 owner 裁决栏。公共 jump、Android 声明和本机测试 Zone 已部署，详见[发布记录](../src/frame/jump/README.md#首次发布记录)。其余 Zone、正式签名新版客户端和真机验收仍待确认。

来源：BuckyOSApp issue #34「buckyos:// 协议的确定」（06-22 起，7 条评论）；BuckyOSApp《BuckyOS 外部调用协议设计》《第三方签名端到端设计》；buckyos《混合 SSO 技术契约》§11；`src/frame/jump/README.md`。

源码基线：buckyos `aafc68a37`、BuckyOSApp `f2a1644e3`、buckyos-websdk `14eb53699`。

涉及仓库：

| 仓库 | 改什么 |
| --- | --- |
| buckyos-websdk | 登记意图和默认页面，转换 Zone 内 URL，按目标 Zone 是否确定生成 jump 链接 |
| buckyos | 两种 jump、桌面二维码、登录页“忘记密码”入口、按配置解析意图、Desktop 保存确认页、`download.create` 目录参数和地址限制 |
| BuckyOSApp | 按意图或指定 URL 打开页面，接入已有的 owner 重设密码页面，配置 Android App Link，维护 `buckyos://` 协议文档 |
| 部署 | 在 aimeta 所在主机上修改并发布 `jump.buckyos.org`，各 Zone 分别配置 `jump.$zonehost` 路由、DNS 和证书 |

## 0. 要解决的事

`buckyos://` 是**从浏览器拉起 BuckyOS 客户端，打开 App 特定页面**的通用机制。网页可以直接发起调用。链接既可以表达“想做什么”，由目标 Zone 按配置选页面，也可以指向一个确定的 Zone 内 URL，直接打开该页。

是否需要 jump，取决于调用方能否确定目标 Zone，以及是否需要浏览器回退。

| 场景 | 入口 | 打开结果 |
| --- | --- | --- |
| 只需拉起客户端 | 直接用 `buckyos://` | 客户端打开目标页 |
| 已知目标 Zone，只需浏览器打开 | 直接用该页的 HTTPS URL | 浏览器打开目标页 |
| 已知目标 Zone，优先客户端，未拉起则用浏览器 | **`https://jump.$zonehost`** | 由目标 Zone 尝试 `buckyos://`，回退到同一目标页 |
| **无法确定目标 Zone**，需要用户选择 | **`https://jump.buckyos.org`** | 客户端或公共 jump 帮用户选定 Zone，再打开对应页面 |

**只有最后一种情况才使用公共 jump。** 即使链接发在第三方网站，只要目标 Zone 已确定，也不经过公共 jump。这样能减少公共服务的流量，公共 jump 故障时各 Zone 的链接仍可用。

以文件为例，**打开分享**和**保存到我的 Zone** 的目标可能不同。

- Alice 分享自己 Zone 里的文件。收件人是谁不影响分享页的位置。要优先拉起客户端，就用 Alice 自己的 `jump.$zonehost`，未拉起时在浏览器打开原分享页。
- 在 #34 的例子里，第三方网站的“保存到 BuckyOS”按钮只知道资源地址，不知道用户要存到哪个 Zone，因此用 `jump.buckyos.org`。用户选定 Zone 并在保存页确认后，由该 Zone 的 OOD 拉取资源。“安装这个 App”也按同一规则选择入口。

这延续了 #34 中关于通用入口（glen0125，06-26）和 Zone 选择的约定（owner，06-26、07-27）。公共 jump 不依赖 SN 账号，主机名只记在用户浏览器本地。第三方提供的主机名仅作候选。两种 jump 都不授予权限，打开确认页的 GET 请求不执行操作。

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
- **公共 jump 主机**（2026-12-11 owner 确认）。`jump.buckyos.org` 和 `aimeta.buckyos.org` 在同一台主机上，本机可通过 SSH 免密登录。现有网关的服务名、配置文件和备份约定见 [config_feed §8.4](../design/arch/config_feed.md#84-用-cyfs-dir-发布)。实施时核对线上实际配置。
- **Zone 侧**：`/sysdlg/app_installer` 已有；未登录时经 `/login?redirect_url=` 回到原页，GET 只展示（契约 §11）。它严格校验参数，遇到不认识的参数报 `unknown_parameter`（[AppInstaller.tsx:74-76](../src/frame/desktop/src/sysdlg/AppInstaller.tsx#L74-L76)）。没有 saveas 页面。
- **文件分享** 已有 Zone 自己的入口 [`https://share.$zonehost/s/<token>`](../src/frame/nfs_server/src/share/serving.rs)。保留现有分享 URL 和访问校验。下文的 `jump.$zonehost` 是为优先拉起客户端设计的入口。
- **下载**：control-panel 的 `download.create` 收 `url`、`filename`、`idempotency_key`，固定存到 `/home/<user>/Downloads`，作为 `download/v1` 任务执行。它只校验 http/https（[download_mgr.rs:583-588](../src/frame/control_panel/src/download_mgr.rs#L583-L588)），不拦环回和内网地址。
- **忘记密码**的 [Desktop 登录页](../src/frame/desktop/src/auth/LoginPage.tsx#L475) 目前展示文字帮助。[客户端 Zone 详情](../../BuckyOSApp/src/pages/main/ZoneDetail.tsx) 已能打开 [owner 重设密码对话框](../../BuckyOSApp/src/features/zone/ResetOwnerPasswordDialog.tsx)，[原生重设命令](../../BuckyOSApp/src-tauri/src/zone/mod.rs#L601) 校验 owner 身份。[密码找回 TODO 的 Q9](forgot-password-owner-key-reset-todo.md#8-owner-裁决2026-12-09) 当时决定先保留文字说明，本次在此基础上增加深链接。
- **二维码生成**可参考[激活页](../src/kernel/node_active/src/components/steps/ResultStep.tsx#L154) 使用的 `qrcode.react`。Desktop 和无构建步骤的 jump 静态页还需接入本地二维码生成能力，见 J5。
- **Zone 身份与浏览器站点**（Q8）
  - 按 BNS 桥接配置，[WebSDK](../../buckyos-websdk/src/namelib.ts#L493) 把 `alice.web3.buckyos.ai` 和 `bob.web3.buckyos.ai` 分别解析为 `did:bns:alice` 和 `did:bns:bob`。客户端按 Zone DID 区分身份。解析前需先确定 Zone 主机，不能把 `jump.`、`share.` 等服务前缀当作 Zone 名的一部分。
  - 浏览器按协议和可注册域判断 [SameSite](https://developer.mozilla.org/en-US/docs/Glossary/Site)。当前 [Public Suffix List](https://publicsuffix.org/list/public_suffix_list.dat) 没有 `web3.buckyos.ai` 条目。上面两个 HTTPS 地址不同源，但仍属同一站点。DID 映射不改变这个判断。
  - [Zone 会话 Cookie](../src/frame/control_panel/src/sys_auth_backend.rs#L982) 不设 `Domain`，只发给对应主机。本地用 Chromium 156 和模拟 HTTPS 站点核对过，访问 Bob 时不会附带 Alice 的 Cookie，但 Bob 页面向 Alice 发起允许携带凭据的请求时，浏览器判为 `same-site`，可以带上 Alice 的 `SameSite=Lax` Cookie。
- **桌面入口**：`sys.<zone>` 是每个 Zone 保留的桌面入口（`app_schema.rs` 保留 `_`、`www`、`sys`）。企业版 Zone `buckyos.ai` 的根域给了官网，桌面在 `sys.buckyos.ai`。

## 2. 方案

### 2.1 `buckyos://` 如何确定要打开的页面

| 方式 | 调用方提供什么 | 谁决定具体页面 |
| --- | --- | --- |
| 按意图打开 | 已登记的 action 和业务参数，如 `file.saveas` 和资源地址 | 目标 Zone 根据用户或系统配置选择处理该意图的 App 和页面，未配置时使用 §4 的默认页 |
| 按 Zone 内 URL 打开 | 已经确定的 Zone、应用和页面地址，如 `app.open` 的 `zone`、`app`、`path` | 调用方已指定页面。客户端和浏览器按同一 URL 打开，保留路径、查询参数和片段，不再按意图另选 App |

例如，`file.saveas` 默认打开系统的“另存为”对话框。用户把保存操作配置给另一个支持该意图的 App 后，原链接就打开该 App 的保存确认页。指定打开“设置 → 隐私”的链接则始终去该页。两种方式都要遵守目标页的登录、权限和确认要求。

意图和目标 Zone 是两个独立的问题。已知要存到 Alice 的 Zone 时，`file.saveas` 仍然是意图，页面由 Alice 的配置决定，不需要公共 jump 选 Zone。

### 2.2 什么时候经过 jump

U1 是可选的 HTTPS 跳转入口，U2 是客户端调用，U3 是 Zone 上的目标页面。网页可以直接使用 U2 或 U3。需要一个既能拉起客户端又能在浏览器继续的链接时，按 §0 选择 U1。

```text
目标 Zone 已知
  U1b 目标 Zone 的 jump ─┬─ 优先发起 U2 → 客户端打开该 Zone 的 U3
                        └─ 未拉起 → 浏览器打开同一 U3

目标 Zone 未知
  U1a 公共 jump ─┬─ App Link 或页面发起 U2 → 客户端选 Zone → 打开 U3
                 └─ 浏览器在公共 jump 选 Zone → 打开 U3
```

- 第三方的“保存到 BuckyOS”只需一个普通 `<a>`。在公共域名上，支持 App Link 的系统可以直接交给客户端，其余情况在浏览器打开选择页。
- Zone 自己的 jump 不依赖公共域名的 App Link。浏览器可能拦截 scheme，用户也可能取消唤起。页面应保留“在浏览器中打开”，不能仅靠超时或窗口失焦判断 App 是否安装。
- 两种 jump 都只处理已登记的调用。外部页面不能传入任意重定向地址。

### 2.3 action 的执行与确认

§2.1 区分如何找到页面。下表按执行位置和确认要求分类。

| 类 | 例子 | 在哪执行 | 参数 | 防护 |
| --- | --- | --- | --- | --- |
| Zone 对话框 | `app.install`、`file.saveas` | 用户 Zone 上的确认页（U3） | 直接放在 URL 里 | 确认页本身：打开只展示，用户确认后才发执行请求；参数按登记表严格校验 |
| 客户端本地 | `app.open`、打开 owner 重设密码页（导航）、`sign.*`（预留） | 客户端 | 导航直接带参数，`sign.*` 用 request object | 导航只打开页面。`sign.*` 用 `request_url` + `request_hash` + `nonce` + `expires_at`（协议文档 §3） |

- Zone 对话框类被重放，后果只是再打开一次确认页，所以不需要 nonce 和过期时间。
- 第三方要能一行 HTML 接入，就不能要求它在服务端托管 request object。
- 协议文档 §2.5 的“导航类”扩成“Zone 对话框类 + 导航类”；§2.3 的必填规则只对客户端本地类里的非导航 action 适用。

## 3. 关键 URL

### U1a 公共 jump（仅在无法确定目标 Zone 时使用）

```text
https://jump.buckyos.org/go/<action>#v=1&<参数>
```

以下两个例子中，网站都不知道用户要在哪个 Zone 完成操作。

```text
https://jump.buckyos.org/go/file.saveas#v=1&url=https%3A%2F%2Fcdn.example.com%2Fa.mp4&name=a.mp4&page_url=https%3A%2F%2Fexample.com%2Fwatch%2F123
https://jump.buckyos.org/go/app.install#v=1&identifier=<应用标识>&ref=<来源说明>
```

- 只接受登记表（§4）中需要选 Zone 的对话框类意图。已指定目标的 `app.open` 和文件分享链接不能进公共 jump。
- `/go/` 前缀供 App Link 认领，根路径和静态资源留给浏览器（Q2）。
- `system/sso/settings.jump_base_url` 只用于覆盖选 Zone 的入口。其缺省值 `https://jump.buckyos.org` 不参与已知 Zone 的链接生成。

| 保留参数 | 含义 |
| --- | --- |
| `v` | 调用格式版本，现在是 `1` |
| `zone` | 第三方建议的 Zone 主机名。只作为候选显示，不覆盖本地记住的 Zone，也不触发自动跳转 |
| `choose` | `choose=1` 时忽略“直接前往”偏好，重新选择目标 Zone |

### U1b Zone 自己的 jump（目标 Zone 已确定）

```text
https://jump.$zonehost/go/<action>#v=1&<参数>
```

`$zonehost` 是目标 Zone 的主机名。以打开 Alice 的“设置 → 隐私”为例，三条 URL 指向同一页面。

```text
U1b  https://jump.alice.web3.buckyos.ai/go/app.open#v=1&app=settings&path=%2Fprivacy
U2   buckyos://app.open?v=1&zone=alice.web3.buckyos.ai&app=settings&path=%2Fprivacy
U3   https://alice.web3.buckyos.ai/app/settings/privacy
```

- U1b 从自身域名确定目标 Zone。忽略公共 jump 的历史偏好，不展示 Zone 选择器，不接受 fragment 里的 `zone`、`choose` 覆盖目标。
- 同样支持已知 Zone 的意图，例如 `https://jump.alice.web3.buckyos.ai/go/file.saveas#v=1&url=https%3A%2F%2Fcdn.example.com%2Fa.mp4`。在 Alice 的 Zone 内按配置解析，无论用哪一端打开，都不能改投客户端默认的 Zone。
- 文件分享由分享方的 jump 承接，回退地址是原来的 `https://share.$zonehost/s/<token>`。分享链接和其中的 token 不经过公共 jump。对应的 U2 转换约束见下文。

两种 U1 都把调用参数放在 fragment 里，避免进入 jump 的 HTTP 请求和访问日志。fragment 对页面脚本可见，不能用来传登录凭据。两种入口下的 `url` 等业务参数由 action 解释，例如 `file.saveas` 的 `url` 是待保存的资源地址。

### U2 客户端调用（`buckyos://`）

```text
buckyos://<action>?v=1&<参数>
```

- **按意图打开**的示例是 `buckyos://file.saveas?v=1&url=https%3A%2F%2Fcdn.example.com%2Fa.mp4`。调用方无需指定由哪个 App 处理。目标未定时，`zone` 和 U1a 一样仅作候选。
- **转换 Zone 内 URL** 时，普通 App 页面沿用 `buckyos://app.open?v=1&zone=<Zone 主机>&app=<app_id>&path=…&window=…`。这里的 `zone` 是必填的目标，不在客户端名单里就拒绝。`path` 以 `/` 开头，可带 query 和 fragment，不能跳到其他主机。
- **`sign.payload`** 预留 `buckyos://sign.payload?v=1&request_url=<https>&request_hash=sha256-<base64url>&source=<origin>`，规则按协议文档 §3，本期不实现。
- 整个 URL 不超过 8192 字节。`deeplink.rs` 现在是 4096，改成和协议文档一致。

#### 指定 Zone 的页面如何转成 U2（Q9）

| 页面 | 客户端目标 | 浏览器回退 |
| --- | --- | --- |
| 普通 App 页面 | 沿用 `app.open`，保留应用内地址 | 原 App 的 HTTPS 页面 |
| 系统对话框 | 指定 Zone 已登记的 `/sysdlg/saveas` 或 `/sysdlg/app_installer` 入口，只传该路由允许的业务参数 | 同一 Zone 的对应入口 |
| 文件分享 | 指定 Zone 的 `share.$zonehost/s/<token>`，保留原访问校验 | 原分享页 |
| 忘记密码（Q6 接入方案） | 客户端内该 Zone 的 owner 重设密码对话框，只做导航 | 该 Zone 的登录帮助，保留手动操作步骤 |

除 `app.open` 外，表中新增导航的 action 名和字段由 A4 在协议文档中定义。只接受登记的目标主机、路径和参数组合，不能透传任意跳转地址。客户端无法处理时保留浏览器回退，不改投其他 Zone。

### U1 与 U2 的转换

- **U1a** 只有在目标未定、action 允许公共 jump 时才能和 U2 机械互换。把 `https://jump.buckyos.org/go/` 换成 `buckyos://`，把 `#` 换成 `?`，保留原参数串。客户端收到公共 App Link 与公共 jump 的“用客户端打开”共用这条规则。
- **U1b** 转 U2 必须保留指定的 Zone。以 `app.open` 为例，从 jump 主机取得目标 `zone`，结合 `app`、`path`、`window` 生成 U2。反向生成 U1b 时用该 `zone` 构造 jump 域名。
- 对已知 Zone 的 `file.saveas` 等意图，U1b 先确定该 Zone 的意图入口 URL，再按 Zone 内 URL 转为 U2（Q9）。这样即使客户端有多个 Zone，也不会把目标当成可替换的候选。

### U3 Zone 内的目标页面

**按意图打开**时，公共 jump 只需知道已登记的 Zone 入口。选定 Zone 后，由该 Zone 读取配置并解析到具体页面，公共 jump 无需读取用户配置。以默认的保存确认页为例。

```text
https://alice.web3.buckyos.ai/sysdlg/saveas?url=https%3A%2F%2Fcdn.example.com%2Fa.mp4&name=a.mp4&page_url=https%3A%2F%2Fexample.com%2Fwatch%2F123
```

- 生成对话框 URL 时去掉保留参数 `v`、`zone`、`choose`，只把登记的业务参数放进 query。现在 jump 只去掉了 `zone`，带上的 `v` 会让 `/sysdlg/app_installer` 报 `unknown_parameter`。
- 公共 jump 请用户填写平时打开桌面用的地址。普通 Zone 填根域，根域不提供桌面的 Zone（如企业版 `buckyos.ai`）填 `sys.<zone>`。公共 jump 不自动加 `sys.`（Q4）。
- 对需要登录的 Zone 确认页，先登录，再回到原页。系统默认页和配置的处理页都要校验参数并展示确认，用户确认后才发起执行请求。
- 用户主动点“换一个 Zone”时，新目标才变为未知，回到 U1a 并加 `choose=1`。固定指向某 Zone 的页面（如文件分享）不提供这个入口。

**按 URL 打开**时，U3 就是原始 Zone 页面。App 页面复用 [websdk 的打开规则](../../buckyos-websdk/src/open_app.ts)，例如 U1b 示例中的 `/app/settings/privacy`。转换时保留页面自身的 query 和 fragment，不能套用对话框的参数过滤规则。

### U4 公共 jump 的选 Zone 偏好设置

```text
https://jump.buckyos.org/
```

- 显示本浏览器记住的 Zone 和“以后直接……”的选择，可以修改、清除。现在这个路径显示“不支持的操作”。
- 本地偏好改为 `localStorage["buckyos.jump"] = { current_zone_hostname, then }`。`then` 取 `"ask"`、`"browser"` 或 `"client"`，分别是每次询问、直接在浏览器前往 Zone、直接用客户端打开。发布前核对线上是否已使用旧的 `auto_jump`。
- `then = "client"` 时，jump 发出 U2 后页面不关，保留“没反应？在浏览器中前往 Zone”和“改设置”，因为客户端可能已经卸载。

### U5 App Link 声明（公共 jump 域名上的静态文件）

```text
https://jump.buckyos.org/.well-known/assetlinks.json              Android，本期
https://jump.buckyos.org/.well-known/apple-app-site-association   iOS，等 iOS 排期
```

- 只认领公共域名的 `/go/` 前缀。自建选择页和各 Zone 的 `jump.$zonehost` 在浏览器中打开。
- `assetlinks.json` 写包名 `com.buckyos.buckyosapp` 和发布签名证书的 SHA-256 指纹；开发版的指纹也可以一起写进去。
- 两个文件都要返回 `Content-Type: application/json`，不能重定向。
- 客户端不在内部重新打开 U1a，以免系统通过 App Link 再次唤起自己。

### U6 桌面端“用手机继续”（Q6）

- 桌面 jump 页本期提供“用手机继续”。在本地按当前目标生成完整 HTTPS 链接的二维码。目标未定时用 U1a，已经选定或指定 Zone 时用 U1b。改变目标后同步更新二维码，手机扫码与点击同一链接的结果一致。
- 用手机系统相机扫码，App 无需新增扫码器。二维码在页面本地生成，不向外部服务提交链接。URL 超出二维码容量时保留原按钮和链接，不截断参数。
- 登录页展开**忘记密码**帮助后，owner 可以直接打开客户端，也可以用手机扫描电脑上的二维码。目标是当前 Zone，二维码使用 U1b。链接只带定位该 Zone 和打开重设页面所需的信息，不带密码、助记词、签名或会话凭据。
- **客户端确认**沿用现有流程。客户端先核对目标 Zone 和当前账户的 owner 身份。打开页面本身不重设密码，用户在原对话框确认后才走现有签名流程。未安装客户端、身份不匹配或用户取消时保留文字帮助。普通成员仍按原说明联系管理员。浏览器回退到帮助页后不自动再次拉起 App。
- 预留的签名二维码也使用 HTTPS 链接，取代签名文档 §5.3 的自定义 JSON。上述密码重设入口不依赖通用 `sign.payload` 上线。

### 编码与长度

- 参数一律用 `URLSearchParams` 编码和解析（空格编码成 `+`），各处一致。
- 每个参数只能出现一次。
- 整个 U1、U2 不超过 8192 字节；单个参数的上限写在登记表里。

## 4. 登记表（第一期）

所有 `buckyos://` 设计统一维护在 BuckyOSApp 的[《外部调用协议》](../../BuckyOSApp/doc/BuckyOS外部调用协议设计.md)。以下导航名称与参数已同步到 A4 和共享用例。

运行时登记表由 websdk 的 `buckyos/invoke` 维护，App 和 Desktop 直接使用。jump 保持无构建步骤，使用一份拷贝，测试时对照 websdk 的用例文件。

| action | 类 | 默认页面或转换规则 | 参数 | 说明 |
| --- | --- | --- | --- | --- |
| `app.install` | Zone 对话框 | `/sysdlg/app_installer` | `identifier`（必填）、`ref` | 原 jump 的 `app_installer`。`options`（目标节点、安装参数）和 `task_id` 是 Zone 内部用的，不对第三方开放；Zone 内部调用照旧 |
| `file.saveas` | Zone 对话框 | `/sysdlg/saveas`（新） | `url`（必填，http/https，≤ 4096 字节）、`name`（建议的文件名）、`page_url`（来源页，http/https） | 见 §5.3 |
| `app.open` | 客户端本地（导航） | 指定 Zone 的 App 页面 | 见 U2 | 可直接调用或经 U1b 拉起，不走 U1a |
| `dialog.open` | 绑定 Zone 的对话框 | 指定 Zone 的意图入口，`direct=1` 时直接打开系统页 | `zone`、`intent`、相应业务参数、可选 `direct=1` | 对应显式 URL 的回退页带 `#direct` |
| `share.open` | 绑定 Zone 的分享页 | `https://share.$zonehost/s/<token>` | `zone`、`token` | 保留 NFS 分享校验 |
| `owner.reset` | 客户端本地（导航） | owner 密码重设对话框 | `zone` | 回退到当前桌面的 `/login#forgot-password` |
| `sign.payload` | 客户端本地 | — | 见 U2 | 预留，本期不实现 |

action 命名沿用协议文档：点分，只用小写字母、数字和连字符，不能有下划线。所以 `app_installer` 改名为 `app.install`。

## 5. 各端行为

### 5.1 jump 页（buckyos `src/frame/jump`）

**公共 jump（U1a）**

1. 路径是 `/go/<action>`。未登记或不允许经公共 jump 发起的操作显示“不支持的操作”。
2. 本地记住了 Zone、`then` 不是 `ask`、fragment 里也没有 `choose=1` 时，按 `then` 直接走。
3. 其他情况显示：
   - Zone 主机名输入框，预填记住的值；第三方给的 `zone` 只显示为“来源页面建议”，用户点了才填入；
   - “在浏览器中前往”和“用 BuckyOS 客户端打开”两个按钮；
   - “以后直接这样做”勾选框；
   - “还没有 BuckyOS？”，链到官网下载页。
4. 主机名只接受裸 hostname（沿用现有的 `normalizeZoneHostname`），跳转固定用 `https://`。

**Zone 自己的 jump（U1b）**

1. 按 Zone 的域名和路由校验目标，生成指向同一页面的 U2 和 U3。对指定页面保留原地址，对指定意图使用该 Zone 的意图入口。
2. 优先尝试 U2，未安装客户端或唤起被拦截时回到 U3。无法可靠判断唤起结果时，保留直接打开 U3 的链接，避免客户端已经打开后浏览器又自动开一份。
3. 使用本 Zone 的静态资源。整个流程不请求公共 jump，失败时也不转到公共 jump 选 Zone。

**两种 jump** 都按浏览器语言选中文或英文，不加载第三方脚本。部署时按 README 设置响应头：CSP（含 `frame-ancestors 'none'`）、`Referrer-Policy: no-referrer`、`Cache-Control: no-store`、`X-Content-Type-Options: nosniff`。

桌面端按 U6 展示“用手机继续”。用户已选定 Zone 后，“用客户端打开”和二维码都绑定该目标。仅填入或展示来源页面建议的主机名不算用户选定。

### 5.2 App（BuckyOSApp）

1. `deeplink.rs` 同时接受 `buckyos://` 和 `https://jump.buckyos.org/go/`。后者先校验属于 U1a 允许的意图，再换成 U2。两种链接的长度上限改为 8192 字节。
2. 已指定目标时，沿用 `app.open` 的名单校验，只打开指定 Zone 的已登记页面。重设密码入口核对 Zone DID 和 owner 身份，无需先登录该 Zone。仅对目标未定的意图按客户端名单选 Zone。
   - 只有一个 Zone：直接用；
   - 有多个：弹出选择，`zone` 候选在名单里就预选它；
   - 没有 Zone：提示先添加 Zone，不打开 U1a（会循环回 App）。
3. 对按意图打开的调用，选定后按客户端现有的“名单内 Zone 页面”规则打开意图入口，由 Zone 按配置决定最终的 U3。
4. Android：在 `tauri.conf.json` 的 deep-link 里加 `https://jump.buckyos.org` 的 App Link（`appLink: true`，路径前缀 `/go/`）。iOS 等排期后再加 Associated Domains。

### 5.3 Zone（buckyos）

**意图对应的页面**

Zone 在已登记的入口解析意图。用户配置了处理该意图的 App 时，按配置打开该 App 的相应页面，否则使用 §4 中的默认页面。第三方只能提供登记的业务参数，不能指定替代确认页。浏览器和客户端共用这套配置。

**`/sysdlg/saveas` 默认确认页（Desktop，Q5）**

- 主信息是 OOD 实际要去访问的地址：用大字显示资源 URL 的主机，完整 URL 可以展开。
- 文件名预填 `name` 或从 URL 推出，可以改。
- 保存位置默认 `Downloads`，可以用系统文件选择器（`mode: 'folder'`，要求可写）换到别的目录。
- `page_url` 显示为“来源页面（对方提供，未验证）”。jump 设了 `no-referrer`，确认页拿不到可信的来源。
- 资源主机是私网地址（家里的 NAS、路由器等）时给醒目提示，不拒绝。
- 用户确认后调 `download.create` 并显示进度；完成后给“在文件中打开”和“返回来源页面”（用户点击才离开）。
- 第一期只支持直链。只给了视频页地址的流媒体不支持：下载到的不是媒体文件时如实显示，不做提取器。

**`download.create`（control-panel，Q7）**

- 新增可选参数 `dir`（目标目录）。第一期限定在调用者自己的 home 下，缺省仍是 `Downloads`。
- 加地址限制，对所有调用生效：拒绝环回、未指定地址、链路本地（含 `169.254.169.254`、`fe80::/10`）和 OOD 自己的地址；私网段放行。
- 在 HTTP 客户端的 DNS 解析钩子里按解析结果过滤。这样每次重定向和实际连接用的都是检查过的地址，DNS rebinding 也一并挡住。URL 里直接写 IP 的情况单独检查。

### 5.4 websdk

新模块 `buckyos/invoke` 共用 §4 的登记表。

- `buildJumpUrl` 区分未确定的目标和明确的目标主机，分别生成 U1a 或 U1b。目标主机与第三方建议的 `zone` 分开传入。明确给出的主机无效时直接报错，不能回退到公共域名。
- `formatInvokeUrl`、`parseInvokeUrl` 复用 `buckyos/open-app` 的解析和格式化逻辑，支持直接调用 U2。
- `jumpToInvoke`、`invokeToJump` 按 §3 区分两类入口。生成浏览器地址时，意图用 `zoneDialogUrl(host, action, params)` 构造 Zone 入口，指定页面按对应的 Zone 内 URL 规则转换。
- `hybrid_sso.ts` 里的 `JUMP_ACTION_PATHS`、`buildJumpUrl` 改为从新模块转出。目前没有调用方，直接改，不保留旧路径。
- 用例文件 `tests/invoke_vectors.json`，jump 和 App 都跑。

## 6. 任务

### 协议文档与实现的依赖关系

- A4 先写明 U2 的导航格式，W1 据此提供构造、解析和转换用例。每次新增或修改 action，同步更新协议文档、登记表、SDK 示例和用例，标明已实现、计划中或预留。
- J5 提供本地二维码，J4 提供已知 Zone 的跳转。登录页 Z5 和客户端 A5 共同接入这两项能力，复用已有 owner 重设密码流程。

### buckyos-websdk

- W1 `buckyos/invoke` 模块和用例文件（§5.4）。
- W2 `hybrid_sso.ts` 改为转出。SDK.md 分别给出直接拉起客户端、已知 Zone 优先用客户端、第三方未知 Zone 的 `<a>` 示例。

### buckyos

- J1 公共 jump 支持 `/go/<action>` 路径、去除保留参数、`then` 偏好、`choose=1`、根路径设置页、“用 BuckyOS 客户端打开”和英文界面。
- J2 jump：登记表拷贝和对照用例的测试；更新 README。
- J3 在 `src/frame/jump` 准备公共站点的发布文件，包括根页、`/go/<action>` 的入口页、静态资源和 `/.well-known/assetlinks.json`。在 README 记录 P1 的发布、验证和回滚步骤。
- J4 Zone 提供 `jump.$zonehost`，按 U1b 拉起客户端或回退原页，覆盖 Zone 文件分享场景。
- J5 在两种桌面 jump 页接入“用手机继续”，为 Z5 提供本地二维码生成方式。优先复用现有依赖，静态页将生成代码随站点分发，不引入外部脚本或在线制码服务。
- Z1 Desktop `/sysdlg/saveas` 确认页和路由（§5.3），默认保存到 `Downloads`，支持修改保存目录，补齐 Desktop 现有 10 种语言文案。
- Z2 `/sysdlg/app_installer` 和 `/sysdlg/saveas` 加“换一个 Zone”。
- Z3 `download.create` 加 `dir`，对所有调用统一实施 §5.3 的地址限制，覆盖直连和重定向。
- Z4 Zone 按配置解析已登记的意图，未配置时使用默认确认页。
- Z5 在 [LoginPage.tsx](../src/frame/desktop/src/auth/LoginPage.tsx#L475) 的“忘记密码”帮助中提供“在 BuckyOS App 中打开”和手机扫码入口，保留现有手动步骤（U6）。
- D1 更新混合 SSO 契约 §11 和 `design/key url.md`，说明两种页面寻址方式、两个 jump 域名的使用边界及 Q8 的 DID 与浏览器站点差异。协议细节链接到 A4。

### BuckyOSApp

- A1 `deeplink.rs` 接受公共 jump 的 App Link，长度上限 8192 字节。
- A2 支持按意图和按 Zone 内 URL 打开页面。仅在目标未定时选 Zone。
- A3 Android App Link 配置。
- A4 持续维护 [《外部调用协议》](../../BuckyOSApp/doc/BuckyOS外部调用协议设计.md)（Q9）。
  - 为每种调用记录 action、版本、参数及校验、Zone 选择或绑定方式、页面映射、客户端确认与浏览器回退规则，并给出可验证的 URL 示例。补齐系统对话框、分享页和 owner 重设密码入口。
  - §2.3、§2.5 说明按意图和按 URL 寻址的区别，以及各类 action 的确认要求。
  - §5 的 SDK 通道同时说明直接调用和两种 HTTPS 入口。
  - §6.2 的 `link.buckyos.org` 改成公共 jump 域名，限定 App Link 的范围。
  - 区分已登记的意图与未登记 action 的通用兜底（§8）。
  - `sign.payload` 标为预留。
- A5 新增只打开指定 Zone 重设密码对话框的客户端导航，复用 `ResetOwnerPasswordDialog` 和现有 owner 校验，禁止链接直接触发签名或改密。

### 部署

**P1 修改并发布线上 `jump.buckyos.org`（与 aimeta 共用主机）**

1. 从本机免密 SSH 登录，核对 `aimeta-gateway` 当前生效的配置、jump 的域名解析、证书和站点目录。记录修改前的站点版本和 aimeta 服务状态，按 [config_feed §8.4](../design/arch/config_feed.md#84-用-cyfs-dir-发布) 备份网关配置及原站点文件。
2. 在现有网关中为 `jump.buckyos.org` 配置独立的 HTTPS 站点和静态目录。仅对该主机名配置 §5.1 的响应头和 `/go/` 路由，保持 `aimeta.buckyos.org` 的配置订阅和模型下载路由不变。
3. 发布 J3 的文件，检查配置后使其生效，执行 §7.3 的公网验收。记录发布版本和验证结果。若影响同机服务，恢复原配置和站点文件并复验。

**P2 发布 Android App Link 声明**

将 Android 发布签名证书指纹写入 `assetlinks.json`，随公共站点发布并按 U5 验证。

**P3 部署各 Zone 自己的 jump**

核对各 Zone 的 `jump.$zonehost` 域名解析、证书和网关路由，确保跳转页及其静态资源由本 Zone 提供。

## 7. 验收

### 7.1 直接调用与已知目标 Zone

| 场景 | 预期 |
| --- | --- |
| 浏览器直接打开 U2，客户端已安装 | 拉起客户端并进入指定 App 的具体页面，无需访问任一 jump |
| 同一 `file.saveas` 意图，切换默认处理 App | 未配置时打开系统确认页，配置后打开相应 App 的确认页。指定 URL 的链接不受此配置影响 |
| Alice 的 U1b，客户端默认 Zone 是 Bob | 始终打开 Alice 的页面，保留 query 和 fragment。客户端无法打开时在浏览器继续，不切到 Bob |
| 第三方网站已知要保存到 Alice 的 Zone | 生成 U1b，按 Alice 的配置打开保存确认页。目标主机填写错误时报告错误，不生成 U1a |
| Alice 的文件分享链接，客户端未安装或 scheme 被拦截 | 浏览器打开 Alice 的原分享页，保留分享访问校验，不要求收件人选 Zone |
| 屏蔽 `jump.buckyos.org`，重复以上用例 | 结果不变。检查网络请求，页面、脚本和回退链路均未访问公共 jump |

### 7.2 第三方无法确定目标 Zone（U1a）

| 环境 | app.install | file.saveas |
| --- | --- | --- |
| 桌面 Chrome，没装客户端 | jump 选 Zone → 浏览器里的 Zone 确认页 → 安装 | 同左，文件出现在 Downloads |
| 桌面 Chrome，装了客户端 | jump → “用 BuckyOS 客户端打开” → 客户端窗口里的确认页。勾选记住偏好后，第二次起直接用客户端打开 | 同左 |
| Android Chrome，装了 App | 系统通过 App Link 直接交给客户端选 Zone，不加载公共 jump 页面 | 同左 |
| Android Chrome，没装 App | jump → 浏览器里的 Zone 确认页 | 同左 |
| 微信内置浏览器 | jump 能打开；客户端按钮被拦时提示到浏览器打开 | 同左 |
| 系统相机扫 U1a 二维码（Android，装了 App） | 进 App | 进 App |

另外要验：

- 公共 jump 拒绝 `app.open` 和指定 Zone 的分享页。Zone 自己的 jump 拒绝覆盖目标的参数。
- 第三方带 `zone=<别人的 Zone>` 时仅显示为候选，不按候选自动跳转。
- 偏好是“直接在浏览器前往”时带 `choose=1`：显示选择页。
- 未登录：先登录，再回到确认页。
- 确认页刷新或重复打开：不会重复执行。
- 用 `file.saveas` 和其他 `download.create` 调用方分别验证直连及重定向。环回、未指定、链路本地和 OOD 自身地址均被拒绝。其他私网地址允许访问，保存确认页显示提示。
- 主机名输入 `https://x`、`x:443`、`user@x`、`x/path`：拒绝。
- 保存位置默认是 `Downloads`，改选后文件写到所选的可写目录。后端拒绝写到调用者 home 之外。

### 7.3 公共站点上线与同机服务回归

- 从公网访问 `https://jump.buckyos.org/`、`/go/file.saveas` 和 `/go/app.install`，核对 HTTPS 证书、§5.1 的响应头和页面内容。用 §3 的完整 U1a 链接验证选 Zone 和参数传递。
- `https://jump.buckyos.org/.well-known/assetlinks.json` 直接返回 HTTP 200 和 `application/json`，包名及证书指纹与发布版一致。
- 对照发布前后的结果，确认 `aimeta.buckyos.org` 的 `/aicc/stable/snapshot.jwt` 和已有 `/ndn/<ObjId>` 下载链接仍正常工作，两个域名的请求均由各自的站点处理。

### 7.4 桌面扫码与忘记密码

- 扫码前未选 Zone 时，手机收到完整 U1a。在桌面选定或切换 Zone 后，扫码打开相应的 U1b。二维码超出容量时，原有的打开方式仍可用。
- 从 Alice 的登录帮助扫码，手机上即使默认使用 Bob，也只打开 Alice 的 owner 重设页面。整个过程不经过公共 jump。仅打开、重复扫码或取消均不触发签名和密码变更。
- owner 确认后走已有重设流程。非 owner、未添加该 Zone、未安装客户端时均能查看手动说明，不循环唤起客户端。

### 7.5 协议与身份

- 用 W1 的共享用例验证 A4 中的 URL 示例。拒绝未登记的路由、主机与路径不匹配、试图覆盖目标 Zone 的参数。对照 U2 的表格核对客户端目标和浏览器回退页。
- 使用 Alice 和 Bob 两个 HTTPS Zone，验证客户端分别匹配各自的 DID。即使浏览器把请求判为同站，两个 Zone 仍分别校验会话、权限及用户确认，不把同站视为已授权。

## 8. 不做（以及不加的机制）

- 不给 Zone 对话框类加 nonce、过期时间和 request object：重放只是再打开一次确认页。
- 公共 jump 保持静态，只用手填或浏览器记住的 Zone，不接 SN 会话或 App、扩展提供的 Active DID。
- 不做浏览器扩展：桌面客户端已经常驻并注册了 scheme。
- 第一期用 `file.saveas`、`app.install` 等已登记的 action 表达意图，支持配置处理页面。暂不开放接收未知类型的 `buckyos://intent?type=…` 或第三方自定义 action（`x.*`、反向域名）。
- 不把结果回传给第三方（callback）：saveas、app.install 的结果，用户在自己的 Zone 里看到。
- 不做流媒体提取（yt-dlp 一类），也不支持需要登录 Cookie 的资源。
- 本期只约定 `sign.payload` 的 U2 格式和 HTTPS 链接、二维码的选用规则，不在公共 jump 开放签名。实现与 #30（根密钥签名）一起另立 TODO。
- 不在第三方页面里用 iframe 嵌 Zone 确认页。采用顶层导航，确认页限制被嵌入，避免点击劫持。不能仅靠 `SameSite` 区分不同 Zone（§1、Q8）。

## 9. 设计决定与待 owner 裁决事项

**已同步到方案**的决定包括 Q1、Q3 的入口与部署，Q5、Q7 的保存目录与地址限制（§5.3），Q6 的二维码（U6）和 Q9 的导航规则与文档维护（U2、A4）。忘记密码作为二维码的首个接入场景，具体方案见 Z5、A5。

**尚未确定**的是 Q2（路径）、Q4（桌面地址）和 Q8 中是否申请加入 Public Suffix List。Q8 的 DID 映射已核对，申请与否不阻塞本期开发。

| # | 问题 | 建议 | owner 答复 |
| --- | --- | --- | --- |
| Q1 | 浏览器入口如何选择 | 见 §0 | 已确定。网页可直接用 `buckyos://`。需要 jump 时，已知目标用 `jump.$zonehost`，仅目标不明时用 `jump.buckyos.org` |
| Q2 | 两种 jump 的路径 | 统一用 `/go/<action>`，便于识别 action。U1a 与 U2 直接转换，U1b 与 U2 转换时保留目标 Zone | |
| Q3 | 公共 jump 托管 | 见 §6 P1 和 §7.3 | 已确定。沿用 `aimeta.buckyos.org` 所在主机，将 `jump.buckyos.org` 的线上修改和发布纳入本期开发任务 |
| Q4 | 根域不是桌面的 Zone | 让用户填自己打开桌面用的地址（`sys.<zone>`），jump 不自动加 `sys.`。另一种是 jump 一律跳到 `sys.<zone>`，但这样用户在根域的登录还要再交接一次，而普通 Zone 的根域本来就是桌面 | |
| Q5 | saveas 的保存位置 | 默认 `Downloads`，确认页上可以换目录 | 按建议 |
| Q6 | jump 页在桌面上是否显示“用手机继续”的二维码 | 本期提供本地二维码，接入已有的 owner 重设密码流程（J5、Z5、A5） | 可以做，我记得忘记密码可以接上这个流程（增加依赖） |
| Q7 | `download.create` 的地址限制范围 | 对所有调用生效，不只 saveas：拒绝环回、链路本地和 OOD 自己的地址；私网放行，并在 saveas 确认页提示 | 按建议 |
| Q8 | 是否申请把 `web3.buckyos.ai` 加进 Public Suffix List | 按 Zone DID 区分身份。若还希望浏览器把不同用户的 Zone 视为不同站点，可另行评估 PSL 申请及其对父域 Cookie 的影响（§1） | 原理上我们是按zone did区分的，现在host to name 后,web3.buckyos.ai的域名会变成不同的did:bns:xxx,自动实现区分 |
| Q9 | 如何把已有的系统对话框和分享页 URL 表达为 U2 | 普通 App 页面沿用 `app.open`。其他页面按已登记的 Zone 内路由转换，明确指定目标 Zone，限制可用的主机和路径。具体字段在 A4 定稿 | 按建议，所有的buckyos:// 设计要有文档维护 |

## 10. 顺带发现，不在本 TODO

- 混合 SSO 契约 §11 写着“jump 页面（静态）不在本仓库”，实际已经在 `src/frame/jump`。
- websdk 的 `OpenAppRequest.zone` 是 Zone DID，`buckyos://app.open` 里的 `zone` 是主机名，同名不同义，要在协议文档里写清楚。
- 企业版 Zone 的网关分流（`post_gateway.yaml`）没有把 `/sysdlg` 交给 control-panel，`https://buckyos.ai/sysdlg/...` 会落到官网。Q4 如果选“填 `sys.` 地址”，这里就不用改。
