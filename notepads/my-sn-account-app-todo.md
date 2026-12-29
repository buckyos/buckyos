# My SN Account App TODO

2026-12-27 立项。2026-12-29 已完成代码和本地验证，线上配置与真实 Zone 验收待确认，见 §7。

来源：owner 12-27 提出，用 SN 激活码激活的用户，除了预设的 SN AICC Provider，还应该有一个 My SN Account App 来管理自己的 SN 账号，“否则现在充值的界面用户都不知道怎么开”。

代码基线：buckyos `4a09e99ea`、sn-business `0f246063`。下文现状都是读码结论，没有实测。

## 0. 做完以后是什么样

1. Zone 主人在桌面上看到“我的 SN 账号”。
2. 打开后看到：SN 账号名、AI 余额、当前使用的 AICC 服务器和 relay。
3. 点“充值”或“管理账号”，浏览器打开 SN 网站的对应页面，**已经登录好**。
4. AI 余额用完的通知，以及 AI Center 里 SN Provider 的充值入口，也走同一条路。

**App 只显示状态和提供入口。** 充值、账单、KYC、切换服务器都用 SN 网站现有的页面，不在 BuckyOS 里重做。

## 1. 立项时的现状

**免登录打开 SN 网页，服务端已经有了。**

- 设备登录接口 `POST /api/user/login_by_device_token` 可以带 `redirect_url`，返回一次性的 `sso_nonce`（[routes.rs:165](../../sn-business/src/modules/sn_user_api/src/http/routes.rs#L165)）。
- 浏览器打开 `/api/user/sso_callback?nonce=…&redirect_url=…`，SN 写入登录 Cookie 并跳到目标页，nonce 默认 60 秒有效（[web_sso.rs](../../sn-business/src/modules/sn_user_api/src/http/web_sso.rs#L128)）。
- SN 网页只有 Cookie、没有本地登录记录时，也能识别为已登录（[shared.tsx:36](../../sn-business/src/sn/apps/www/src/app/components/demo2-patterns/billing/shared.tsx#L36)）。
- `redirect_url` 的域名必须在 `allowed_redirect_hosts` 里，默认是空的，一律拒绝。仓库里没找到线上配置，需要确认。

**BuckyOS 侧缺的是一个代主人登录的服务。** 生成设备 token 和登录的函数已有（[sn_user_client.rs](../src/kernel/buckyos-api/src/sn_user_client.rs#L64)），目前只有 AICC 在用。

**怎么判断一个 Zone 有 SN 账号。** 激活码没有保存下来，激活后写的 `start_config.json` 里没有它。但三种激活方式（激活码、钱包、助记词恢复）都会开启 SN 的 AI Provider，而它要求 `ZoneDocument.sn` 不为空（[system_config_builder.rs:56](../src/kernel/scheduler/src/system_config_builder.rs#L56)）。**所以用 `ZoneDocument.sn` 是否为空来判断。** 钱包和恢复的用户同样有 SN 账号，也应该看到这个 App。

## 2. 方案

### 2.1 做成 Desktop 内置应用

对用户来说和预装一样：激活后就在那里。

| | 内置应用（采用） | 预装 pikg |
| --- | --- | --- |
| 只给有 SN 的 Zone | 前端按条件显示 | 预装列表对所有 Zone 都一样，要新增条件字段和升级处理 |
| 已激活的老用户 | 升级 BuckyOS 后自动出现 | 预装列表只在激活时写入，要另做补装 |
| 取得 SN 登录链接 | 用主人的 Control Panel 会话 | 要给这个 App 单独开权限 |
| 更新 | 跟随 BuckyOS 版本 | 可以单独更新 |

单独更新的好处不大，经常变化的充值和管理页面都在 SN 网站上。

### 2.2 Control Panel 新增两个方法

都只允许 Zone 主人用 Control Panel 会话调用，检查照 `zone.domain.*` 的做法（[zone_domain.rs](../src/frame/control_panel/src/zone_domain.rs#L43)）。

**`sn.account.status`** 返回账号名、SN 域名、relay、AICC 状态和余额。

- relay 来自 SN 的 `zone.get_info`，node_daemon 已经每小时刷新一次，存在 `sn_zone_info.json`。
- 余额来自 SN 的 `/api/v1/credit/ai-token/summary`，用设备登录得到的会话读取。
- AICC 服务器和状态读本机 AICC 已经查到的结果，**App 自己不查 `provider.profile`**，避免多一个入口触发老账号激活。
- 每一项单独失败、单独显示，SN 连不上时仍显示已知的内容。

**`sn.account.open`** 参数是 `recharge` 或 `manage`，返回要打开的地址。

- 地址优先用 #920 的 `recharge_url` 和 `manage_url`；没有时用 `/billing/ai-token` 和 `/userinfo`。
- 地址的域名和 SN 相同时，返回免登录链接；不同时直接返回原地址，不带登录信息。
- 拿不到免登录链接时返回原地址，用户自己登录，不报错。
- **免登录链接等于登录凭据**：点击时才生成，不预取，不写日志，不放进通知。

### 2.3 其他入口

- **余额用完的通知。** 现在链接直接指向 Provider 的余额页（[balance_notice.rs](../src/frame/aicc/src/service/balance_notice.rs)），用户点开会停在 SN 登录页。SN 的 Provider 改为打开这个 App。
- **AI Center。** 现在没有充值入口，#920 会给 SN Provider 加“充值”和“管理”。这两个入口直接调用 `sn.account.open`。

## 3. 任务

实施时 #920 已合入，已接入本机 AICC 的 Provider 状态和页面地址。

### 第一步：能打开、能充值

- [ ] S1 sn-business：已在 release、nightly、nightly2 和本地虚拟机配置中将 SN 自身域名加入 `allowed_redirect_hosts`。待核对线上生效值。
- [ ] S2 sn-business：nonce 存在进程内存里，`sn-user-api` 多实例时回调可能落到另一个实例。仓库中三个集群均为单实例，已加配置测试。待核实线上实际副本数，扩容前需要改成共享存储。
- [x] S3 sn-business：已复现并修复切换 SN 账号后网页仍显示旧用户名或邮箱的问题。
- [x] P1 `sn_user_client.rs` 支持带 `redirect_url` 登录并返回 nonce。设备 token 里的 `appid` 由调用方传入。
- [x] P2 Control Panel 实现 `sn.account.status`（账号、SN、relay、余额）和 `sn.account.open`。会话只留在内存里，日志里去掉 nonce 和 token。
- [x] D1 Desktop 加内置应用 `my-sn-account`：`DESKTOP_BUILTIN_APP_IDS`、`desktopDefaults.ts`、`registry.tsx`、图标、各语言文案。
- [x] D2 只在 `ZoneDocument.sn` 不为空、且当前用户是 Zone 主人时显示。条件加在 `withAccountBuiltins`（[backend-apps.ts:138](../src/frame/desktop/src/app/backend-apps.ts#L138)），终端已经在这里按 Zone 主人过滤。`apps.list` 返回 `is_zone_owner` 和 `has_sn`。
- [x] D3 点按钮时先开窗口，再填地址，否则会被浏览器拦截。在 BuckyOS App 里用 `buckyos.openExternalUrl`。
- [x] D4 手机和桌面两种布局。
- [x] D5 放到默认桌面：`SEED_SHORTCUTS` 加一条（[desktopFolder.ts:128](../src/frame/desktop/src/models/desktopFolder.ts#L128)）。不用另写条件，账号打不开的应用，桌面本来就不显示它的快捷方式。
  - 电脑：排在第三行末尾，现在是设置、应用服务、用户与 Agent 三个，还有空位。
  - 手机：第三行已经排满四个。直接追加会多出一行，建议放在时钟下面的空位，不挪动其他图标。

### 第二步：接上其他入口

- [x] E1 SN Provider 的余额通知改为打开这个 App，[notifies.ts](../../buckyos-client-libs/packages/desktop-shared/src/activity/notifies.ts) 加对应的跳转规则。
- [x] E2 AI Center 的“充值”和“管理”由 [sn-aicc-provider TODO](sn-aicc-provider-todo.md) 的 D3 添加，先直接打开地址。这里只把打开方式改为 `sn.account.open`。

### 第三步：#920 完成后

- [x] F1 显示当前 AICC 服务器和状态，例如“正在切换服务器”。
- [x] F2 `recharge_url`、`manage_url` 改用 profile 返回的地址。

自搭的开源 SN 没有充值页和余额接口，App 只显示账号、relay 和 AICC 状态，不显示用不了的按钮。

## 4. 验收

勾选项已在本地自动化测试中验证。涉及激活、实际充值、部署和真机的场景保留待验。

- [ ] 用激活码激活的新 Zone，主人不看文档就能找到并打开充值页，全程不输入 SN 密码。
- [ ] 钱包激活、助记词恢复的 Zone 也能看到这个 App。
- [ ] 新激活的 Zone，手机和电脑的默认桌面第一屏都有这个图标，原有图标的位置不变。
- [ ] 老 Zone 升级后在“全部应用”里自动出现，不需要重新激活，桌面布局不变。
- [x] 没有 SN 的 Zone、非主人的用户看不到它；直接调用两个方法也会被拒绝。
- [ ] 改过 Zone 密码、和 SN 密码不同的用户，同样能免登录打开。
- [x] 免登录链接用过一次或超过 60 秒后失效。
- [ ] 发布后在整条链路的日志里查不到 nonce 和 token。
- [x] SN 不可用时，App 能打开并说明原因。
- [ ] 充值后回到 App，余额会更新。
- [ ] 桌面浏览器、手机浏览器、BuckyOS App 里都能打开。

## 5. 不做

- 不在 BuckyOS 里做支付、KYC、账单，也不做 relay 和 AICC 的切换界面。
- 不做修改 SN 密码、注销账号。
- 第一版不要求再输一次密码。主人能打开 Control Panel，就能打开自己的 SN 账号页。

## 6. 已裁决

**Q1. 做成 Desktop 内置应用，不做预装 pikg（owner 12-27）。** 理由见 §2.1。

**Q2. 放到默认桌面（owner 12-27）。** 新账号的桌面上有这个图标。老用户的桌面不动，在“全部应用”里能找到，用“恢复默认桌面”也会补上。

## 7. 实施与验证记录

- [Control Panel](../src/frame/control_panel/src/sn_account.rs) 重新校验主人会话，按请求使用设备登录。测试覆盖无 SN、非主人、非 Control Panel 会话、同源回调、跨域直达、登录失败回退和部分状态缺失。
- [桌面](../src/frame/desktop/src/app/my-sn-account) 和 BuckyOS App 共用 `apps.list` 的 `is_zone_owner`、`has_sn`。本地浏览器使用模拟服务验证桌面和手机布局、独立页、切回刷新与原生打开调用。消息卡片和手机通知栏都能直接进入账号页。本地联调使用工作区的 `@buckyos/desktop-shared`。正式构建桌面和客户端前需先发布包含新跳转规则的 0.1.1 版本。
- SN 站点在新 Cookie 的账号和本地记录不一致时舍弃旧资料。本地 Chromium 验证了空浏览器和已登录另一个账号时的充值、管理入口。服务端默认有效期下，首次回调设置 Cookie，重放和等候 61 秒后回调都被拒绝。
- 上线时核对 release 的 `sn.buckyos.ai`、nightly 两套环境的 `sn.buckyos.io` 和各自实际运行的 `sn-user-api` 单实例配置。网关及 HTTP 服务需要使用已去除请求查询参数日志的版本。真实激活、升级、充值和客户端真机流程仍需联调。
