# 混合 SSO 技术契约

日期：2026-10-21。状态：阶段 A 交付物，随实现迭代；与代码冲突时以代码和本文同步修订为准。

初版依据为[混合 SSO PRD](<BuckyOS 混合SSO PRD.md>) v0.2、[实施 TODO](<../../../notepads/done/hybrid-sso-implementation-todo.md>) §4 已定决策（D-1～D-9、Q-01～Q-10、S-1、P-1、P-2）和 [UserType.md](<../../../product/users_and_agents/UserType.md>)。§8.5 描述拟议的 App 访问邀请、系统登录邀请及用户管理记录。§9.1 记录已有归属 Zone 的 DID 联合登录。§9.3 描述拟实现的 `Login from`，区分外部用户访问获邀 App 与在本地普通账号上使用 OAuth 登录。

## 1. 组件职责

| 组件 | 负责 | 不负责 |
| --- | --- | --- |
| verify-hub | 校验凭据并签发 token pair：密码、专属邀请 secret、DID 联合 code；refresh / logout / delegate；family 持久化（§7）；签名 claims 中的认证方式与会话上限；canonical 侧签发与兑换联合 code | 浏览器 Cookie、入口与资源授权、发送通知 |
| Control Panel（CP） | 浏览器编排：`/sso_*` 回调与 Cookie、pending（state / nonce / 回跳）；专属邀请管理与重发通知；自助注册建号；Zone SSO 开关；入口描述编排；DID 登录发起与回调；canonical 侧 consent | 资源成员资格与 grant |
| 资源服务（msg-center、AI Workspace、HomeStation） | 入口记录、资源 grant、按方法开放受限会话、资源级撤销 | 签发会话 |
| WebSDK | 当前身份（Account / External / Anonymous）、拒绝原因码解析、jump URL 构造 | 判定授权 |
| Gateway | 路由与静态页面；`check_oauth` 只认 App target 的普通会话 | 受限会话授权（由服务判定） |
| jump | 选择或绑定目标 Zone 并导航；不持有任何凭据 | 认证、授权 |

Origin / CSRF：浏览器写 Cookie 的接口只有 CP 的 `/sso_callback`、`/sso/did_callback`、`/sso_refresh`、`/sso_logout`，以及返回 token 的 `auth.*` kRPC。它们都是 host-only Cookie + `SameSite=Lax`；`auth.*` 只接受 POST JSON（不接受表单），跨站页面无法发出携带 JSON 的同源请求而不触发 CORS 预检，CP 不返回 CORS 允许头。回调 GET 只消费服务端 pending（一次性 nonce / state），不接受页面提供的 token。

## 2. 可信主体与当前身份

### 2.1 主体

| 类别 | 判定 | `sub` | 账号记录 | DID 来源 |
| --- | --- | --- | --- | --- |
| Account | `principal_kind=user` 且无 `external` | user_id | `users/<user_id>/settings` | `users/<user_id>/doc` 的 `id`（OwnerDocument） |
| External | `principal_kind=user` 且 `external: true` | DID 字符串 | 无 | `sub` 本身 |
| Anonymous | 无 verify-hub 会话 | — | 无 | 无；AIWS 资源主体 `guest:<hash>` |

- **账号 → DID 的唯一真相源是 `users/<id>/doc`**。`users/<id>/profile.did` 只是展示资料的一部分；system-config 拒绝非管理者写入与 doc 不一致的 `profile.did`（§3.5），所有服务改为读 doc（`ControlPanelClient::get_user_did`）。profile 中 `system_contact.did` 不再参与身份或收件人判定。
- **user_id 稳定且不可复用**：删除只把 `state` 置为 `deleted`，记录保留，`user.create` 以 `KVAction::Create` 写入，同名再建失败。
- **原生 DID 的 External 入驻**：同一 DID 之后被接受为本 Zone 账号时，DID 登录改为映射到该账号；旧 External 会话保持原 claims 直至过期，不升级。`user.invite.accept` 必须携带该 DID 经联合登录取得的 Control Panel 用户会话，并提交匹配的 OwnerDocument；匿名或密码会话不能接受邀请。
- §9.3 的 OAuth 身份分流为拟议能力。verify-hub 按本 Zone 解析的 Google DID 为获邀的外部 App 访问者签发 External 会话。普通账号绑定 Google 后仍按 `users/<id>/doc` 识别为 Account。两者分别匹配各自的 DID、邀请和授权。
- 展示资料（昵称、头像）不决定授权主体。
- **App 代登录的账号**（§5.6）也是 Account：`sub` 是 CP 为 `(app_instance_id, external_account_id)` 创建的 Limited 账号；`auth_method=app_access_token`，target 是签发 code 的 App 实例。

### 2.2 当前身份响应

CP 的 `/sso_refresh` 与 `auth.current_identity` 返回 `identity`（Rust：`buckyos_api::CurrentIdentity`；TS：`CurrentIdentity`）：

```json
{"kind":"account","user_id":"acme-c1","did":"did:bns:acme-c1.test","user_type":"limited",
 "show_name":"Alice","zone_host":"test.buckyos.io","auth_method":"exclusive_invite",
 "restricted":true,"scopes":["account_self","msg_group","aiworkspace","homestation","aicc"],
 "password_set":false}
{"kind":"external","did":"did:bns:alice","show_name":"Alice","zone_host":"b.example",
 "auth_method":"did_federation","restricted":true,"scopes":["msg_group","aiworkspace","homestation"]}
{"kind":"anonymous"}
```

- `/sso_refresh` 返回 `{session_token, identity}`；`user_info` 字段删除（开发期直接迁移）。SDK 缓存按 `zone_host + kind + user_id|did` 绑定，身份变化时清空缓存，不回退旧身份。
- `auth.login` 的返回保留 `user_info`（密码登录必为 Account），另加 `identity`。

## 3. 会话 claims、上限与默认拒绝

### 3.1 新增签名 claims

| claim | 类型 | 说明 |
| --- | --- | --- |
| `auth_method` | `password` \| `exclusive_invite` \| `did_federation` \| `assertion` \| `app_access_token` | family 建立方式；delegate、refresh 继承。`app_access_token`：App 为其外部客户代登录（§5.6，2026-10-24） |
| `restricted` | bool，缺省 false | 受限会话；缺省即普通会话 |
| `scopes` | string[]，仅 `restricted=true` 时出现 | 批准的上限，见 3.2 |
| `external` | bool | 已有，见 2.1 |

§9.3 的拟议 OAuth 会话须记录外部认证方式和具体来源，以便区分使用 Google 或密码登录的同一 Account，以及接受 Google 访问邀请的 External。上表枚举为现有实现。

服务端 family 记录（§7）另存来源（专属邀请 ID / 版本、联合 canonical）、父 family、绝对期限；这些不进 claims。

### 3.2 上限（`SessionScope`）

| scope | 开放内容 |
| --- | --- |
| `account_self` | 本人 settings 读取、profile 读写、通讯录（按 `can_edit_contacts`）、改密（按 `allow_password_change`）、首设密码、本人桌面状态、获准 App 列表 |
| `msg_group` | msg-center 群与 Session 路径（Session Guest）、群消息发送、带引用上下文的附件读取 |
| `aiworkspace` | AI Workspace（受 grant 约束，不含创建 / 导入 / 复制 / 列全体主体） |
| `homestation` | HomeStation 读与评论 |
| `aicc` | AICC 推理、模型与 Provider 列表、本人额度查询；能用的资源由可见性策略决定（AI Center Token 额度 PRD §3.4） |

| 主体 | `restricted` | `scopes` |
| --- | --- | --- |
| Admin / User（任何认证方式） | false | — |
| Limited（任何认证方式） | true | 全部五项 |
| External | true | `msg_group`、`aiworkspace`、`homestation` |
| 受限会话的 delegate 子会话 | 继承父会话 | 继承父会话 |

- **旧会话不增权**：refresh、grace 与 delegate 的新 claims = 旧 claims ∩ 当前账号类型的上限。Limited 升级为 User 后旧会话仍受限，要获得新权限须重新登录；User 降为 Limited 后，下一次 refresh 即收窄（access 至多残留 15 分钟）。
- sudo 只能经 `sudo_by_password`，或所有者账号经 `sudo_by_jwt`（所有者私钥签的一次性声明，见 [verify-hub](verify-hub.md)「sudo 机制」）；受限会话不签发 sudo（Limited 的 `sudo_by_password` 拒绝，受限账号的 `sudo_by_jwt` 也拒绝）。

### 3.3 默认拒绝的闸口

`buckyos-api` runtime：

- `verify_trusted_session_token(token)`：验签后，若 `restricted=true` 且不是“本 App 运行时收到指向自身实例的会话”，返回拒绝 `session_kind_not_allowed`。约 11 个不认识受限会话的服务因此自动拒绝。
- `verify_session_token_opened(token, scope)`：服务对某方法显式开放受限会话时调用；`restricted=false` 直接通过，`restricted=true` 要求 `scope ∈ scopes`，否则 `session_ceiling_exceeded`。
- `enforce(req, action, resource)` 经 `verify_trusted_session_token`，受限会话默认拒绝；`enforce_opened(req, action, resource, scope)` 是开放版本。
- system-config 不用 runtime 验签，在 `process_request` 单独实现：受限会话只允许 `account_self` 范围的键（本人 `settings` 读、`profile` 读写）且仍过 RBAC。

开放清单（SSO-04 审计表在 TODO 附录维护）：verify-hub（refresh / logout / 首设密码由 CP 代调）；CP 的 `auth.*` 与 `account_self` 方法；msg-center `group.*`、群消息发送、群附件、本人通讯录；AI Workspace 全部方法（类别受限）；HomeStation 读与评论。

### 3.4 App target

受限会话可以换到获准 App 实例（App availability 在签发时判定），App 后端收到的 token target 等于自身实例时通过闸口；App 用自己的服务身份调用系统服务，不转发用户的受限会话。

### 3.5 身份字段写保护（PRE-01 / 02）

- scheduler 不再给 `su_<user>` 生成本人 `settings` / `doc` 写规则；改密、首设密码、类型 / 组 / 状态变更全部经 CP 业务方法，由 CP 校验后以服务身份写入。
- system-config 对 `users/<id>/profile` 的写入（set、set_by_json_path、append、exec_tx、create）：写入者不是管理者（kernel / system / ood / root / admin / su_admin）时，结果中的 `did` 必须等于 `users/<id>/doc` 的 `id`；删除 profile 同样拒绝。

## 4. 拒绝原因码（D-4）

### 4.1 Wire

kRPC 失败响应增加可选字段（buckyos-base kRPC）：

```json
{"error":"access denied: resource_grant_missing","code":"access_denied",
 "data":{"reason":"resource_grant_missing","adjust":{"party":"sharer","location":"share_panel"},
         "service":"aiworkspace","method":"doc.read"},"sys":[17]}
```

- Rust：`RPCErrors::Detailed(RPCErrorDetail{code, message, data})`；服务端 dispatch 把它序列化为上面的字段，客户端 kRPC 解析回同一变体。`buckyos_api::AccessDenial::from_rpc_error` 按 `code == "access_denied"` 取出并反序列化 `data`。
- TS：`RPCError.code` / `RPCError.data`；`accessDenialOf(error)` 返回类型化结果。
- 不带 `code` 的旧错误保持原样；页面只按 `code` / `reason` 分支，不解析 `error` 文本。

### 4.2 原因码与调整方

| reason | 含义 | adjust.party | adjust.location | 访客侧显示 |
| --- | --- | --- | --- | --- |
| `session_kind_not_allowed` | 此类会话不开放该方法（产品边界） | `product` | — | 此类账号不支持该功能 |
| `session_ceiling_exceeded` | 超出会话来源 / 上限 | `self` | `reauth` | 请重新登录后再试 |
| `resource_grant_missing` | 缺少资源授权，或资源不存在（访客侧合并） | `sharer` | `share_panel` | 联系分享者 |
| `entry_unavailable` | 入口关闭、过期或未允许该方式 | `sharer` | `share_panel` | 链接不可用，联系分享者 |
| `zone_method_disabled` | Zone 未开启自助注册 / DID 登录 | `admin` | `cp:sso_settings` | 联系管理员 |
| `account_state` | 账号停用、待激活或已删除 | `admin` | `cp:users` | 联系管理员 |
| `credential_state` | 专属邀请过期 / 被替换、密码已设置、无密码、请求时间超出范围 | `self` | `credential` | 按页面提示操作 |
| `source_revoked` | 来源（专属邀请、联合）已撤销 | `admin` | `cp:exclusive_invites` | 联系分享者 |
| `authorization_unavailable` | 授权状态无法确认（依赖服务故障） | `none` | — | 稍后重试 |

- 管理员侧（非受限会话）看到 `adjust`；访客侧只看类别和“联系分享者 / 管理员”。对受限或匿名调用者，资源不存在与无授权一律返回 `resource_grant_missing`。
- 服务日志记录结构化拒绝（主体、类别、服务 / 方法、reason），不记录 token 与 secret。
- 登录、入口等预期失败的方法沿用“成功信封 + `status`”（如 `auth.prepare_app_launch`），`status` 为 `denied` 时附带同一 `AccessDenial`。

## 5. 凭据状态机

### 5.1 密码状态

`login_by_password` 和 `sudo_by_password` 在查询账号前检查 `login_nonce`（Unix 毫秒）。与 verify-hub 时间相差超过 8 小时，返回 `credential_state`，请求时间落后时 `detail` 为 `login_nonce_too_old`，超前时为 `login_nonce_in_future`。恰好相差 8 小时通过时间检查。

`UserSettings.password_state`：`set`（缺省）| `unset`。`unset` 时 `password` 为空串。verify-hub 的 `login_by_password` / `sudo_by_password` 先判状态：`unset` 返回 `credential_state`，不进入摘要比较。DID-only 的 External 没有账号，不会走到密码路径。

### 5.2 专属邀请记录

存储：system-config `services/control_panel/exclusive_invites/<invite_id>`，owner 为 CP，写入用 CP 服务身份，`revision` 由 system-config 版本做 CAS（exec_tx 的 main key 版本）。

```json
{"invite_id":"ei-7q3kz9m2x4","user_id":"acme-c1",
 "issuer":{"kind":"user","user_id":"devtest"},
 "channel":{"kind":"email","target_hint":"a***@acme.com"},
 "resource":{"service":"msg-center","kind":"group_session","group_did":"did:bns:support.test","session_id":"t-123","title":"工单 #123"},
 "return_path":"/messagehub?sessionId=t-123",
 "state":"active",
 "credential":{"version":2,"digest":"<base64url sha256(secret)>","issued_at":1792540800,"expires_at":1792713600,"state":"active"},
 "resend":{"requested_at":1792800000,"count":1},
 "created_at":1792500000,"updated_at":1792800000}
```

- 链接：`https://<zone_host>/sso/invite/<invite_id>#s=<secret>`。secret 32 字节随机数 base64url，只在 fragment，不进入请求行、日志、Referer；只保存摘要。
- 有效期固定 48 小时（Q-01）。`credential.state`：`active` | `superseded`（被新版本替换）| `consumed_by_password`（账号已设密码）。
- 一个账号可有多个邀请（Q-10：同客户多工单复用账号，签发方显式指定 `user_id`）；重发只替换同一邀请的资格（Q-02）。

### 5.3 登录判定（`verify-hub.login_by_exclusive_invite`，由 CP 代调）

按顺序：

| 条件 | 结果 |
| --- | --- |
| 邀请不存在或 `state=revoked` | `source_revoked`（不存在与撤销合并） |
| 账号非 Active | `account_state` |
| `password_state=set` | `credential_state` + `password_required`：原地址作入口，用密码登录 |
| secret 摘要不等于当前版本，或 `credential.state≠active` | `credential_state` + `link_replaced` |
| `now > expires_at` | `credential_state` + `expired`，可申请重发 |
| 其它 | 签发 `auth_method=exclusive_invite` 的受限 token pair；family 来源 = `{invite_id, version}`；首次访问不消费资格 |

一次性 callback 仍由 CP pending nonce 保证（60 秒、单次取出）。

### 5.4 首设密码（P-1）

`auth.invite.set_password {new_password_hash}`，调用者为该账号本人会话且 `password_state=unset`。CP 以服务身份执行同一 exec_tx：`password`、`password_state=set`、该账号全部专属邀请 `credential.state=consumed_by_password`；随后调用 `verify-hub.revoke_families {subject, auth_method:"exclusive_invite", except_family:<当前>}`。保留当前终端；其它经免密资格建立的 family 立即不能 refresh，旧 access 至多 15 分钟。`allow_password_change` 不因此改变（Limited 默认仍不能常规改密）。

并发顺序：首设密码的 exec_tx 在 verify-hub 撤销之前提交；verify-hub 签发专属邀请会话时重读账号与邀请，读到 `password_state=set` 即拒绝，因此设密码提交之后不再产生新的免密会话。在提交前已签出的 family 由随后的 `revoke_families` 撤销。

### 5.5 重发（D-9）

- `auth.invite.request_resend {invite_id}`（公开，同一邀请 10 分钟内只受理一次）：仅当邀请 active、账号未设密码、资格已过期或被标记时受理；写 `resend.requested_at`，向签发方发 System Notify（`notify.send`，`to_user=issuer.user_id`，正文含账号与资源标题，不含 secret）。返回 `{status:"submitted"|"rate_limited"|"not_applicable"}`，不返回链接。
- 签发方在 CP“专属邀请”管理处调用 `user.exclusive_invite.rotate {invite_id}`：生成新版本资格（旧版本 `superseded`），新链接只在本次响应中出现一次；签发方经原渠道发出。系统不发送 SMTP / SMS。
- App 签发方的记录见 §5.6。

### 5.6 App 签发的登录码与 `verify-hub.login_by_app_access_token`（EXT-09，2026-10-24；`kind=link` 见 EXT-11）

App 为自己的外部客户代登录（[应用扩展实施 TODO](../../../notepads/done/self-host-group-extension-todo.md) D-5 / D-7）。复用专属邀请的记录结构与判定表，差别只在签发方、有效期和一次性。`credential.kind`（`link` 缺省 | `code`）标明记录的凭据是 `/sso/invite` 链接的 `#s=` 还是 App 页面兑换的一次性 code，两者不互换：`login_by_exclusive_invite` 只接受 `link`，`login_by_app_access_token` 只接受 `code`，不符返回 `entry_unavailable` + `credential_kind`（排在“记录不存在 / 撤销”之后、账号状态之前）。

- **开关**：`services/control_panel/app_login/<app_instance_id>` → `{enabled, updated_by, updated_at}`，缺省关；owner 以 CP 用户会话调 `apps.app_login.set`。关闭时 CP 对每个绑定账号调 `revoke_families {subject, source_app_instance_id}`。
- **绑定表**：`services/control_panel/app_identities/<app_instance_id>/<digest>` → `{user_id, created_at, last_issued_at, issue_count}`，`digest = base64url(sha256(app_instance_id "\n" external_account_id))`；外部账号原文不落盘。
- **签发** `user.app_login.issue {external_account_id, kind?: "code" | "link", user_id?, show_name?, resource?, return_path?}`：调用者必须是 `principal_kind=app`、target 为自身实例的服务会话。无绑定则新建 Limited 账号 `<app label>-<16 hex>`（不入系统组、`password_state=unset`、无 canonical zone）并写绑定；显式 `user_id` 必须等于已绑定账号。写一条 `ExclusiveInvite`：`issuer={"kind":"app","app_instance_id"}`、`channel.kind="app"`、`credential` 版本 1、有效期 **10 分钟**、`resource` 为 Session 时随后以 App 身份调 `group.invite_session_guest`。返回 `{user_id, code: "<invite_id>.<secret>", expires_at, invite, new_account}`，code 只出现这一次。每实例每分钟最多 60 次签发。
- **App 客户链接。** `kind="link"` 返回 `/sso/invite/<id>#s=<secret>`，48 小时内可复访。CP 核对实例开关和实装路由，verify-hub 签发签发实例的会话。对于工单，签名 claims 携带群与 Session，msg-center 对每次工单操作核对两者。客户设密码、链接过期或关闭 App 代登录时，旧免密凭据按对应状态处理。管理员签发的专属邀请另走 §5.3。
- **兑换** `auth.app_login.exchange {code, nonce, return_path?}`（CP 公开方法，按来源 IP 限流 30/分钟）→ CP 代调 `verify-hub.login_by_app_access_token {code, nonce, target: App 实例}`（CP-only），判定顺序：

| 条件 | 结果 |
| --- | --- |
| code 格式错误、记录不存在或 `state=revoked` | `source_revoked` / `revoked` |
| 账号非 Active / 非 Limited | `account_state` |
| `password_state=set` | `credential_state` + `password_required` |
| 摘要不等于当前版本 | `credential_state` + `link_replaced` |
| `credential.state=consumed` | `credential_state` + `consumed` |
| `now > expires_at` | `credential_state` + `expired` |
| 记录不是 App 签发，或 `target` ≠ 签发实例 | `entry_unavailable` + `target_mismatch` |
| 开关关闭，或 App 停用 / 卸载（`check_app_runtime_session`） | `source_revoked` + `app_login_disabled` / `app_runtime_*` |
| 同一 code 已兑换且 nonce 相同 | 返回原 token pair（verify-hub 内存保存至 code 到期） |
| 同一 code 已兑换且 nonce 不同 | `credential_state` + `nonce_mismatch` |
| 其它 | 签发 `auth_method=app_access_token`、`restricted=true`、`scopes=[msg_group, account_self]`、target=该 App 实例的 token pair；family 来源 `{"kind":"app_login", app_instance_id, invite_id, version}` |

  兑换成功后 CP 把记录的 `credential.state` 置为 `consumed`（`SetByJsonPath`，只改该字段与 `updated_at`），并像专属邀请一样走 pending nonce → `/sso_callback`，cookie 落在 **App 子域**（host-only），再回到 `return_path`。
- **续期**：refresh 复核账号与类型（收窄）、记录 `state=active`、开关与 App 运行态；target 为 App 实例时 `app_availability` 策略不参与（App 本身为该账号作保），target 为 control-panel 的 `kind=link` family 照常走 target 策略。任一项失败 → `source_revoked`，family 删除。
- **范围**：这是 Account 的受限会话，CP 对它开放与 CP 受限会话相同的 `account_self` 方法（§3.3 的闸口把“App 签入、target 为 App 实例”的会话视同自助会话，因为它运行在 App 子域、经网关 `/kapi/control-panel` 到达）；msg-center 按 `msg_group` 放行 `group.*`，账号没有个人投递记录。App 后端继续用自己的服务身份调系统服务，不转发客户会话（§3.4）。

## 6. 会话与撤销矩阵（D-5、Q-03、Q-04）

| 事件 | 旧 access | refresh（含 grace） | delegate / callback | 流与订阅 |
| --- | --- | --- | --- | --- |
| 资源撤销（移出 / 封禁 Session、grant 撤销、入口关闭、资源删除、作为授权依据的移组） | 下一次受保护请求拒绝 | 不受影响 | 不受影响 | 下一次投递前复核 |
| 账号停用 / 删除 | ≤15 分钟 | 拒绝 `account_state` | 拒绝 | access 到期未续即断 |
| 类型降低 | ≤15 分钟 | 收窄上限 | 收窄 | 同左 |
| 类型升级 / 入组 | 不增权 | 不增权 | 不增权 | — |
| 首设密码 | 当前终端保留；其它免密终端 ≤15 分钟 | 其它免密 family 拒绝 | 同左 | 同左 |
| 专属邀请撤销 | ≤15 分钟 | 该来源 family 拒绝 `source_revoked` | 拒绝 | 同左 |
| 专属邀请自然到期 | 不影响 | 不影响 | 不影响 | — |
| App 代登录关闭 / App 停用、卸载（§5.6） | ≤15 分钟 | 该 App 签入的 family 拒绝 `source_revoked` | 拒绝 | 同左 |
| App 登录码到期 / 已兑换 | 不影响已签会话 | 不影响 | 新兑换拒绝 | — |
| logout / 单设备撤销 | ≤15 分钟 | 拒绝 | 未消费 callback 失效 | 同左 |
| DID 联合会话满 30 天 | ≤15 分钟 | 拒绝，须重新联合 | 拒绝 | 同左 |
| canonical logout / 改密 | 不传播（已知风险） | 不受影响 | 不受影响 | — |
| 受限会话的父 family 撤销 | ≤15 分钟 | 子 family 拒绝 | 拒绝 | 同左 |

- 普通（非受限）CP→App delegate 保持独立 family（现有行为）；受限会话的 delegate 子 family 依赖父 family。
- 授权状态无法确认（依赖服务读失败）一律拒绝 `authorization_unavailable`，不使用过期缓存。
- msg-center 组 reload 失败、HomeStation 联系人缓存：`contact.check_membership` 对系统组投影在请求时读取当前用户组；HomeStation 授权判断不使用 30 秒缓存，上游失败即拒绝。

## 7. family 持久化（D-6）

SQLite：`<BUCKYOS_ROOT>/data/var/verify-hub/sessions.db`（`get_buckyos_service_data_dir("verify-hub")`），单连接，写操作在事务内。

```sql
CREATE TABLE IF NOT EXISTS families (
  family_key TEXT PRIMARY KEY,      -- "<sub>_<target_key>_<session_id>"
  subject TEXT NOT NULL,
  principal_kind TEXT NOT NULL,
  target TEXT NOT NULL,             -- AuthTarget canonical key
  session_id TEXT NOT NULL,
  claims TEXT NOT NULL,             -- JSON: external / restricted / scopes / auth_method
  source TEXT,                      -- JSON SessionSource，可空：exclusive_invite / did_federation / app_login（§5.6）
  parent_key TEXT,                  -- 受限 delegate 的父 family
  absolute_exp INTEGER,             -- 联合会话 created_at+30d；本地会话为空
  created_at INTEGER NOT NULL,
  refresh_jti TEXT NOT NULL,
  refresh_exp INTEGER NOT NULL,
  session_jti TEXT NOT NULL,
  session_exp INTEGER NOT NULL,
  prev_refresh_jti TEXT,
  prev_rotated_at INTEGER
);
CREATE INDEX IF NOT EXISTS families_subject ON families(subject);
```

- 不存 token 明文。grace 分支按记录中的 jti / exp / claims 重新签出同 jti 的 pair（内容等价，签名可能不同）。
- 轮换 CAS：`UPDATE … WHERE family_key=? AND refresh_jti=?`，影响行数为 0 即按现有 Grace / LoggedOut / Reused 规则判定。撤销直接删除行；未消费 pending 随行消失。
- refresh 与 grace 都先复核：账号状态与类型（收窄上限）、来源（专属邀请未撤销）、`absolute_exp`、受限子 family 的父 family 存在。
- 密码登录和 sudo 共用内存中的 nonce 防重放记录。记录保留到 `login_nonce + 8 小时` 所在秒结束，令牌过期和登出均不会提前清除。verify-hub 重启后内存记录丢失。
- 单实例：scheduler 的 verify-hub 期望实例数为 1。数据目录不在 OOD 之间同步；verify-hub 被调度到另一 OOD 或恢复旧数据时，删除 `sessions.db`，所有会话重新登录。sessions.db 不进入备份（恢复旧库会复活已撤销 family），不宣称多副本或故障切换可用。

## 8. 入口与资源授权（D-8）

### 8.1 Zone SSO 设置

system-config `system/sso/settings`（缺省即全部默认值）：

```json
{"self_register_enabled": true, "did_login_enabled": true, "jump_base_url": "https://jump.buckyos.org"}
```

- 两个开关默认开启（D-8a）；没有全局 Guest 开关。`jump_base_url` 为空或缺省时用正式默认值。
- CP：`sso.settings.get`（管理员）/`sso.settings.set`（管理员，sudo 不要求）；公开方法 `auth.sso_config` 只返回 `{self_register_enabled, did_login_enabled, jump_base_url}`。

### 8.2 入口描述

```json
{"entry":{"service":"aiworkspace","entry_id":"se-3f9a"},
 "resource":{"kind":"workspace","title":"DJ 电台","owner_name":"DJ"},
 "methods":{"guest":true,"password":true,"self_register":true,"did_login":false},
 "zone_disabled":["did_login"],
 "state":"active","expires_at":null}
```

- 资源服务的公开方法返回入口原始允许方式（AIWS `entry.describe`、msg-center `group.describe_entry`）；CP `auth.entry.describe {service, entry_id}` 再与 Zone 开关求交，`zone_disabled` 列出被 Zone 关闭的方式（分享面板据此显示“已被 Zone 设置关闭”）。
- 公开描述只含标题、类型、所有者展示名，不含正文、成员或客户名单。入口不存在、关闭、过期统一 `state:"unavailable"`。
- `password` 表示“已有本 Zone 本地账号可登录”；`self_register` 隐含 `password`。

### 8.3 AI Workspace 入口

工作区的分享入口指向一个已有逻辑组。入口决定谁可以加入，组的 ACL 决定成员可以在哪些资源上执行哪些操作。`local.sqlite` 的 `share_entries` 表保存入口 ID、`group_id`、允许方式、状态、过期时间、可选加入人数上限和创建记录。对外使用的 ID 为 `<workspace_id>~<se_…>`。[表定义](../../../src/frame/aiworkspace/store/src/schema.rs) · [入口实现](../../../src/frame/aiworkspace/store/src/entries.rs)

- 持有工作区 `manage` 权限的用户调用 `ws.create_entry {group_id, methods, expires_at?, max_joins?}`。目标组在工作区任何资源上都不能持有 `manage` 或 `run`。例如，分享者先给编辑组指定画布的编辑权限，再生成通向该组的入口。
- `entry.describe` 返回有效入口的 `resource.path` 和允许方式。`ws.join_entry {entry_id}` 检查入口状态、登录方式及 Zone 开关。入口允许 Guest 时，持浏览器访客令牌的 `guest:` 主体也可以加入，已认证用户可以沿用自己的身份加入。
- 对首次加入该组的主体，服务检查 `max_joins`，再向 `acl_members` 写入 `group_id`、`member` 和来源 `via_entry`。已在组内的主体重复加入保持原成员记录。`ws.join_entry` 成功时返回 `workspace_id`、`entry_id`、`group_id` 和 `joined`。
- `ws.close_entry {entry_id, remove_members?}` 停止新成员经该入口加入。默认保留已有成员。设 `remove_members: true` 时，一并移除来源为该入口的成员关系。
- **工作区页面在自己的源上**（AI Workspace 内核架构改进 T4-8，2026-10-28）：`entry.describe` 返回的 `resource.path` 和 `ws.join_entry` 返回的 `path` 都指向资源页——工作区为绝对地址 `https://aiws-<id>.<zonehost>/<workspace slug>`（无 public base 时为 `/`），不再是 Zone 相对路径。该源持有自己的会话：网关把 `aiws-<label>.<zone>` 折到 `aiws` 服务项，Control Panel 解析 `redirect_url` 时同样折叠，登录目标为 `System(aiworkspace)`（已加入可交互登录目标），`/sso_callback` 在该主机落 host-only cookie、`/sso_refresh` 续期。从工作区发起 DID 登录时，联合登录先返回 Zone 根域的 `/login`。根域通过 `auth.prepare_app_launch { service_id: "aiworkspace", redirect_url }` 将已验证的用户交接到原工作区页面。拥有 `aiworkspace` scope 的 External 用户可获得仅含该 scope 的工作区会话，保留原 DID 和绝对到期时间，续期依赖根域会话。所有 `aiws-*` 主机共用该目标：cookie 按主机隔离，token 不绑定工作区，服务按 grant 判权。

### 8.4 Message Hub 入口

- 专属邀请：管理员创建专属邀请时指定 Session，CP 以管理员会话调用 `group.invite_session_guest` 邀请该账号 DID；客户登录后在受限页面接受邀请（`accept_session_invitation`），登录本身不等于加入。
- 公开入口：群 `membership.guest_entry` 增加 `auth_methods: {password, self_register, did_login}`（缺省全 false，即只接受已有成员或邀请）；`group.describe_entry {group_did}` 公开返回群名与方式；访客认证后调用现有 `group.submit_guest_request`。Message Hub 不支持匿名 Guest。

### 8.5 跨 Zone 的 App 访问邀请与系统登录邀请

A 托管资源，B 是收件人。原生账号 DID 由归属 Zone 证明。若邀请指定 Google 来源的外部 DID，A 必须在本区启用该来源、验证账号，并向受邀 App 或服务签发 External token。若 B 用 Google 登录 A 的本地普通账号，verify-hub 按绑定的本地账号签发 Account token，其 DID 取自本地 OwnerDocument。App 后端按本次实际主体检查资源权限。

| 用途 | 谁可申请系统链接、用户打开什么 | A 核对身份后的结果 |
| --- | --- | --- |
| 访问某个 App | App 以自身实例身份向 A 的系统申请链接，只能指定本实例和有权分享的资源。打开链接先看到 A、App、资源与动作。 | 仅为指定实例建立访问会话。App 根据当前 ACL 决定具体读写。持这条链接不会取得 A 的系统登录资格，已有系统资格也不自动取得该资源的权限。 |
| 登录 A 的系统 | 有 Zone 登录邀请权限的 service 向 A 的系统申请链接，链接由 A 根域承载，标明受邀 DID 和登录 A 的用途。服务调用方和其授予权限均由 A 校验。 | 原生 DID 按本区授予的系统登录资格处理。OAuth 系统登录须有显式绑定且可登录的本地普通账号，签发前核对该账号的 DID、状态及系统资格。仅有外部 Google DID 的 App 邀请不建立系统会话。 |
| 客服本地临时身份（已有） | A 为客户建本地 Limited 账号，分配 A 内的 DID，通过 §5 的专属邀请或 App 客户登录机制证明本人持有本地凭据。 | 身份来源是本地凭据，无需向 B 的 Zone 请求证明。App 客户的两种凭据均交付到签发实例，工单链接同时限定群和 Session。两种旧凭据按 §5.6 处理，不可兑换为外部 DID 的系统登录邀请。 |

**申请与签发。** App 在 `app_doc` 中声明申请的邀请等级，安装时为实例选择不超过申请上限的等级，管理员可随时调整。系统按安装实例、现行等级、分享者的资源授权以及定向或开放的请求决定能否发链接。策略调整对新申请和待接受邀请立即生效。已接受的访问仍依赖当前业务授权。

**记录与用户管理。** 每条邀请在 A 返回链接之前必须持久化为 verify-hub 可查的授权依据。记录至少可区分用途、签发方、目标 DID（定向时）、精确实例或系统目标、资源引用、有效状态及期限。App 只可通过受控入口登记自己的授权范围。资源 ACL 由资源提供方继续维护。verify-hub 在签发和续期时检查可信的邀请或已接受的有效授权，包括目标与收件人。分别定义入口关闭、既有访问权被撤销的效果。资源读写每次按当前 ACL 检查。本版按 breaking change 交付，没有跨版本的旧会话需要迁移。CP 以 `resource.share.issue` 登记邀请。业务服务确认授予后，CP 发布独立的接受记录。verify-hub 的 `issue_resource_share_session` 按记录核对 DID 和目标后签发。

定向邀请创建成功后，管理员可以按 DID 在用户管理的「不可登录用户」中查看尚无系统登录资格的收件人、邀请来源与既有 App 授权。开放 App 链接先建无收件人的入口记录，在 B 证明身份并使用该入口时，再登记这个实际 DID 和实例的关系。一个 DID 的多个邀请按同一主体展示，各自保留来源和撤销状态。管理员可以独立为可经归属 Zone 证明的原生 DID 开通系统登录。若要让 Google 访问者登录本 Zone，须创建或选定普通本地账号、明确绑定 Google 来源和账号主体，并授予本地账号相应资格。此时系统登录使用本地账号 DID。原先给 Google DID 的 App 邀请与授权仍属于该外部主体，不随绑定移交。本地账号已有的有效资格继续适用，所有开通操作须幂等且可审计。「不可登录」在此指没有 A 的系统登录资格，与被停用的本地账号、Guest、可登录的 Limited 分开表示。

**浏览器往返。** 定向 App 链接从记录取收件人 DID。开放链接由 B 在用途页选择身份来源。使用原生 DID 时，B 在开放入口填写 DID，按 §9.1 转往归属 Zone 完成身份证明和必要的披露同意。接受面向外部账号的 App 邀请时，B 在 `Login from` 选择 A 启用的提供方，按 §9.3 跳转到该提供方登录。A 用服务器保存的一次性上下文关联邀请、认证来源、目标和准确的返回地址。App 访问回调即使经过 A 根域，也只兑现为受邀目标的访问会话。普通 App 绑定安装者在内的 `AppInstanceId`，工作区等内置服务使用已注册的服务目标并以资源 ACL 限定访问。中转可以使用仅限完成本次交付的短时凭据。根域原有系统会话保持独立。A 校验当前网关路由，在目标主机的一次性回调中写入该主机的 Cookie，最后恢复原资源位置。凭完整 DID 证明、同一收件人与仍有效的系统登录授权才能走系统邀请分支。[开发任务与验收](../../../notepads/cross-zone-resource-share-sso-todo.md)

**归属确认与交付。** CP 在 `app_context` 里签入请求 Zone、目标、主机、DID、回调 URI、state、nonce、PKCE challenge 和期限。归属 Zone 只使用请求 Zone 所发布的 OOD 公钥验签（精简 ZoneDocument 可单独发布由 Zone 主密钥签名的同名设备文档），检查每个请求字段并展示经核验的目标主机。已记住的同意按请求 Zone 与完整 AuthTarget 区分。同一服务下的多个工作区共享这条同意，业务权限仍逐工作区检查。用户可以在归属 Zone 的登录与分享设置通过 `auth.federation.consents`、`auth.federation.forget` 查看并撤回对某个目标的同意。[上下文验证](../../../src/frame/control_panel/src/federation_context.rs)

## 9. 原生 DID 联合（D-7）与外部 OAuth

### 9.1 流程与方法

本节沿用现有协议示例的命名，B 托管资源，A 是身份归属 Zone。§8.5 和 SDK 的 URL 走读另以 A 表示资源 Zone。§9.3 用域名区分执行 OAuth 登录的 Zone 与发邀请的 Zone。

1. B 的 CP 接收 `auth.did.begin {did, redirect_url, purpose?, invite_id?}`。它按 OwnerDocument 确定归属 Zone，保存十分钟有效的 pending 和 PKCE verifier。浏览器经 B 的 `/sso/did_start` 设置本次 state 的 Cookie，随后前往 A 的 `/sso/federate`。
2. A 的 CP 核对当前账号、DID 的归属、B 公布的回调主机及上述签名上下文。用户同意后签发一次性 code。同意保存在 `users/<id>/federation_app_consents`，以 Zone 和目标为键，同时记录资料范围。
3. B 的 `/sso/did_callback` 验证浏览器绑定并消费 pending。其 verify-hub 独立解析 A，经 HTTPS 调用 `exchange_federation_code`，核对实际 DID、目标 Zone、nonce 和用途。
4. 系统登录只向已有 Active 账号签 Account 会话。资源与入驻请求使用 `proof_only:true`，只交付短时、绑定用途和邀请的浏览器身份证明。资源接受成功后由 `issue_resource_share_session` 生成目标会话并在其主机交付。普通 App 的 target 包含安装者，工作区或群由服务 ACL 判权。

### 9.2 Wire

```json
// verify-hub.issue_federation_code（仅 CP 服务会话可调）
{"user_id":"alice","did":"did:bns:alice","client_zone":"did:bns:b","redirect_uri":"https://b.example/sso/did_callback",
 "nonce":"…","code_challenge":"…","profile":{"show_name":"Alice","avatar":null}}
→ {"code":"fc-…","expires_in":60}

// verify-hub.exchange_federation_code（公开，HTTPS；code 本身是凭据，PKCE 绑定 verifier）
{"code":"fc-…","code_verifier":"…","client_zone":"did:bns:b","redirect_uri":"https://b.example/sso/did_callback"}
→ {"status":"ok","assertion":{"did":"did:bns:alice","client_zone":"did:bns:b","nonce":"…","purpose":"login",
   "issued_at":1792540800,"profile":{"show_name":"Alice","avatar":null}}}
→ {"status":"invalid_code"}            // 不存在、已用、过期、verifier / client_zone / redirect_uri 不符

// verify-hub.login_by_remote_verify_hub（仅 CP 服务会话可调）
{"did":"did:bns:alice","code":"fc-…","code_verifier":"…","nonce":"…","redirect_uri":"https://b.example/sso/did_callback","target":{"kind":"system","service_id":"control-panel"}}
→ {"status":"issued","user_id":"alice","token_pair":{…},"profile":{"show_name":"Alice"}}
→ {"status":"verified","did":"did:bns:alice","profile":{"show_name":"Alice"}}  // proof_only
→ {"status":"denied","denial":{…AccessDenial…}}
→ {"status":"canonical_unavailable"}    // 解析或兑换网络失败，可重试
```

- DID 已对应本 Zone 账号但该账号非 Active 时拒绝（`account_state`），不降级签发 External；Zone 关闭 DID 登录时 verify-hub 同样拒绝（`zone_method_disabled`）。External 会话不能 delegate 到 App（v1）。
- code：`fc-` + 32 字节随机数，canonical verify-hub 内存保存 60 秒、单次使用；绑定 DID、client_zone、redirect_uri、nonce、code_challenge、资料范围。
- 兑换主机只来自 DID 解析链；远端 key 不进入本地 `verify-hub` 信任槽，`login_by_jwt` 继续拒绝 verify-hub session。
- 开发环境可在 `system/sso/settings` 设 `dev_federation_http: true` 允许 HTTP 兑换，只用于本机联调。
- consent 资料范围（Q-05）：DID、来源与目标 Zone、公开显示名 / 头像。

### 9.3 Login from 与外部 OAuth 2.0 登录

以启用 Google 的 `example.com` 为例。上游 OAuth 回调确认“使用了哪个 Google 账号”。本 Zone 再按发起时的用途、邀请的收件人和已建立的本地账号绑定决定 verify-hub token 的主体与目标。下面两种用途可以发生在同一个浏览器，须为每次请求分别判断。

| `example.com` 收到什么请求 | 使用哪个 DID | verify-hub 签发什么 |
| --- | --- | --- |
| 仅邀请 Google 用户访问指定 App 或服务 | 本地合成的 `did:web:$accountid.google.com`，例如 `did:web:alice.google.com`。`alice` 是规范 Gmail 地址的用户名。 | 校验邀请后签发本区有效的 External token。按 §2.1，`sub` 是外部 DID，target 为指定 App 实例或服务。接收方校验 token 和资源 ACL，此邀请不授予系统登录资格。 |
| 在本区系统登录页选择 Google 登录普通账号 `alice` | 先在本区创建普通账号或选定已有账号，将经验证的 Google 主体显式绑定到它。本地 OwnerDocument 的 DID 为 `did:web:alice.example.com`，归属 Zone 为 `example.com`。 | 只有绑定、账号状态及资格均有效时才签发本地 Account 会话。按 §2.1，`sub=alice`，当前身份的 DID 来自 `users/alice/doc`。Alice 以后能为同一账号设置密码，以 `alice + 密码` 登录并使用该账号的权限。 |

绑定键为本 Zone 受信的来源和经验证的账号标识。创建、选定已有账号及绑定须经获准的账号流程完成。邮箱、昵称、相同的 `alice` 字样及既有 App 邀请均不足以建立绑定。同一 Google 主体同时关联本地账号和外部 App 邀请时，接受记录决定已授资源资格使用哪个 DID。本地系统登录要求绑定有效。

以下流程以 OAuth 客户端 A 表示实际发起 OAuth 请求的 Zone，此例中为 `example.com`。

**管理员配置。** A 的管理员为每个来源登记固定标识、显示名、身份域 `$webhost`、端点、客户端 ID、受保护的凭据引用、所需 scope、A 已在提供方登记的精确 HTTPS 回调 URI 及启用状态。Google 对应的身份域是 `google.com`，OIDC 发行方是 `https://accounts.google.com`。Google 预设固定端点，自定义来源由管理员登记精确的授权、token 与密钥或账号端点。仅支持 OAuth 2.0 的来源还须配置受保护的当前账号接口及稳定用户 ID 字段。公开配置只返回登录页需要的来源标识和显示名称。[Google Discovery 元数据](https://accounts.google.com/.well-known/openid-configuration) · [OIDC Discovery §4](https://openid.net/specs/openid-connect-discovery-1_0.html#ProviderConfigurationRequest)

1. **选择来源。** 登录页和邀请用途页提供 `Login from` 下拉框，展示 A 已启用且本入口允许的登录来源。使用开放邀请时，用户看清目标，在下拉框选择 Google 并继续，无需填 DID。定向邀请若指定 `did:web:alice.google.com`，A 从受信配置预选 Google，保留完整收件人 DID 供回调后核对。A 未启用该来源时显示「此 Zone 未启用 Google 登录」并保留邀请。登录分流依据受信来源记录，合成的 Google DID 不会触发 `auth.did.begin`、OwnerDocument 或 canonical Zone 发现。
2. **发起 OAuth 登录。** A 的 CP 新建一次性尝试，绑定浏览器会话、所选来源、外部 App/服务访问或本地账号登录用途、预期 DID（定向时）、本次邀请、系统登录或原生联合确认页的准确返回位置、`state` 和 PKCE S256 挑战，OIDC 再绑定 `nonce`。浏览器转到该来源已配置的授权端点。提供方可复用用户在该处的登录态，随后将授权码直接送回 A 的 OAuth 回调。该回调独立于 §9.1 的 `/sso/did_callback`。[OAuth 2.0 授权码流程](https://www.rfc-editor.org/rfc/rfc6749.html#section-4.1)
3. **验证账号。** A 在回调中核对一次性 `state`、来源、回调地址和期限，使用对应的 PKCE verifier 在后端兑换 code，再按下表取得可信主体。多来源回调按授权响应的 `iss` 校验来源，无法提供时为各来源注册不同的回调地址。取消、重放、中途停用或验证失败都不消耗邀请。[RFC 9700 §2.1](https://www.rfc-editor.org/rfc/rfc9700.html#section-2.1) · [§4.4.2](https://www.rfc-editor.org/rfc/rfc9700.html#section-4.4.2)

| 来源 | A 如何验证主体 | 稳定主体键 |
| --- | --- | --- |
| Google 等 OIDC 来源 | 请求 `openid` scope。以受信 issuer 的公钥和配置允许的算法验证 ID Token，核对发行方、客户端受众、适用的 `azp`、有效期和 `nonce`。使用 UserInfo 时核对其 `sub` 与 ID Token 一致。 | 已验证的 `(iss, sub)`。[Google 登录指南](https://developers.google.com/identity/openid-connect/openid-connect) · [OIDC Core §3.1.3.7](https://openid.net/specs/openid-connect-core-1_0.html#IDTokenValidation) |
| 仅 OAuth 2.0 的来源 | 用刚兑换的 access token 调用所配置的账号接口，取当前用户不可变、不可重分配的 ID。缺少稳定 ID 的来源不能作为登录来源。 | 固定的受信来源命名空间和账号 ID。[RFC 6749 §1.4](https://www.rfc-editor.org/rfc/rfc6749.html#section-1.4) |

**来源主体与本地合成文档。** 管理员选择 Google 预设时，CP 固定身份域和端点。Google ID Token 的 `iss` 接受 `https://accounts.google.com` 与 `accounts.google.com`，都记入前者的命名空间。OIDC 必须返回 `email` 和布尔值 `email_verified=true`。纯 OAuth 的受保护账号接口必须提供稳定 ID、邮箱及独立的已验证标记。管理员设置的身份域须位于发行方或账号接口主机所在域或其上级域，且与本 Zone 的本地账号命名空间分开。每个身份域在本区只接一个来源。

邀请选择器与提供方回调使用相同的标签算法。邮箱去首尾空白、全部转小写。Google 预设将 `googlemail.com` 归入 `gmail.com`，移除 Gmail 用户名中的点和加号后缀，再以用户名作为标签。其他邮箱及自定义来源的标签为 `e-` 加规范邮箱 SHA-256 的 RFC 4648 base32 小写无填充编码前 32 字符。首次接受或绑定时原子创建主体记录和标签索引。后续按规范发行方及稳定主体 ID 取回固定 DID，同名邮箱换主体时拒绝。经本区认证的客户端可调用 `sys_config_resolve_oauth_did {source_zone,did}` 查询最小 DID 文档。Gmail 本地部分随 DID 对读者可见。[邮箱向量与存储语义](../../../notepads/cross-zone-resource-share-sso-todo.md)

**恢复原请求。** CP 恢复本次登录的用途、邀请和根域返回位置。分享回调仅建立限本邀请的短期浏览器证明，成功接受后才能交付目标会话。绑定本地普通账号后，按邮箱签发的新邀请指向该本地账号。绑定前尚未接受的外部邀请可用 Google 或已绑定的本地账号会话接受，授权记至本地 DID。绑定前已接受的外部授权仍以外部 DID 在原入口使用。系统登录取已明确绑定且仍可登录的本地账号，签发 `auth_method=oauth` 和 `oauth_source_id`。上游 token 仅由发起 Zone 后端使用。取消、冲突和来源停用保留邀请。[身份记录和回调](../../../src/frame/control_panel/src/oauth.rs)

**跨 Zone 定向邀请。** 资源 Zone A（`a.example`）没有启用 Google。请求邀请 `did:web:alice.google.com` 时，A 在签发阶段拒绝并提示改邀账号 DID。签发后才停用的来源在用途页显示停用。即使 Alice 可以在 `example.com` 通过 Google 登录，也不能用那里生成的文档或系统会话兑现这条邀请。分享者应另行向 **`did:web:alice.example.com`** 发定向邀请。A 按 §9.1 从这个账号 DID 找到归属 Zone `example.com`。Alice 可在归属 Zone 用绑定的 Google 或本地密码登录 `alice`，随后由归属 Zone 证明本地账号 DID。若选 Google，上游 OAuth code 只回 `https://example.com/sso/oauth/google/callback`。原生联合 code 回 `https://a.example/sso/did_callback`，A 在后端向 `https://example.com/kapi/verify-hub` 兑换证明，并仅兑现收件人为本地账号 DID 的邀请。[SDK URL 走读](../../sdk/SSO.md#sso-url-examples)

## 10. 浏览器流程

同一份 App 分享的原生 DID 与 Google OAuth 路径分别列出了浏览器 GET、CP kRPC、两区 verify-hub 之间的服务端请求及落回原 App 的 URL。[SDK URL 走读](../../sdk/SSO.md#sso-url-examples)

| 入口 | 页面（Desktop SPA，公开路由） | CP 方法 |
| --- | --- | --- |
| 系统签发的 App 分享（拟议） | `/sso/share/<invite_id>` | CP 读取邀请及本次登录上下文，按 §8.5 和 §9 处理 |
| 现有资源分享入口 | `/sso/entry?service=&entry=` | `auth.entry.describe`、`auth.login`、`auth.register`、`auth.did.begin` |
| 专属邀请 | `/sso/invite/:inviteId#s=` | `auth.invite.login`、`auth.invite.request_resend`、`auth.invite.set_password` |
| 原生 DID 回跳 | `GET /sso/did_callback`（CP HTTP） | — |
| 外部 OAuth | `Login from` → 提供方授权端点 → 发起 OAuth 的 Zone 登记的 `/sso/oauth/<provider_id>/callback` | CP 按 §9.3 恢复外部目标访问或本地普通账号登录，由 verify-hub 签发对应主体的 token |
| canonical consent | `/sso/federate?…` | `auth.federation.describe`、`auth.federation.approve`、`auth.federation.deny` |

- 登录类方法返回 `{status, sso_nonce?}`；成功后页面跳到 `/sso_callback?nonce=&redirect_url=`（现有 pending，60 秒单次）。`redirect_url` 由服务端解析为本 Zone 路由（现有 `resolve_sso_auth_target`），不接受外站。
- 身份冲突：页面先经 `/sso_refresh` 取当前身份；与入口指定身份不同时显示“继续以 X 进入 / 取消”，取消不调用登录方法、不覆写 Cookie。
- 资源恢复：入口记录的 `return_path`（专属邀请）或页面的原始 URL（分享入口）作为 `redirect_url`；目标失效时页面显示原因码对应提示。

## 11. jump 与外部调用

网页可以直接使用 `buckyos://`。需要浏览器回退时，WebSDK 的 `buckyos/invoke` 用 `buildJumpUrl(action, params, {targetHost, jumpBase})` 生成 HTTPS 链接。静态页位于 `src/frame/jump`，字段和例子见[客户端外部调用协议](../../../../BuckyOSApp/doc/BuckyOS外部调用协议设计.md)。

- 目标未知时，`https://jump.buckyos.org/go/<action>#v=1&…` 只接受 `app.install` 和 `file.saveas`。只有此入口使用 `system/sso/settings.jump_base_url`。第三方的 `zone` 是候选，`choose=1` 忽略保存的跳转偏好。根页可修改或清空偏好。
- 目标已知时，`https://jump.<zone>/go/<action>#v=1&…` 从当前域名绑定 Zone，拒绝 `zone` 与 `choose`，唤起客户端后保留同一页面的 HTTPS 入口。用户填写桌面主机，如 `sys.buckyos.ai`，此时用 `jump.buckyos.ai` 加 `desktop=sys`。解析身份时剥离服务前缀。指定 App 页保留应用路径、query 和 fragment。分享凭据仅在分享方的入口使用，继续由 `share.<zone>/s/<token>` 校验。
- 意图入口分别为 `/sysdlg/app_installer` 和 `/sysdlg/saveas`。query 只含登记的业务参数。Zone 按登录用户的配置或系统配置选处理页，未配置时使用系统确认页。显式指定对话框 URL 的导航以 `#direct` 跳过配置。未登录时先走 `/login?redirect_url=` 回原页。页面拒绝嵌入，打开、刷新和切换 Zone 均不执行安装或下载，用户确认后才提交。只有用户主动选择“换一个 Zone”才回公共入口。
- 忘记密码的 `owner.reset` 只打开指定 DID 的 owner 对话框，浏览器回退到 `/login#forgot-password`。不携带密码或会话，不自动签名。
- `alice.web3.buckyos.ai` 和 `bob.web3.buckyos.ai` 分别映射到 `did:bns:alice` 和 `did:bns:bob`。HTTPS 下两者不同源，浏览器仍可能认为同站。Host-only Cookie 只发给对应主机，同站请求仍可能带凭据。每个 Zone 独立检查身份、来源、权限与确认，不依靠 SameSite 防跨 Zone 请求。

## 12. 持久状态清单

| 记录 | owner | 键 | 唯一性 / CAS | 期限与删除 |
| --- | --- | --- | --- | --- |
| 账号 | CP（system-config） | `users/<id>/{settings,doc,profile}` | Create 防重名；身份字段只经 CP | 删除=state deleted，保留 |
| 专属邀请 / App 登录码 | CP | `services/control_panel/exclusive_invites/<invite_id>` | exec_tx 主键版本 | 撤销后保留记录；App 登录码 10 分钟后只剩审计价值 |
| App 代登录开关 | CP | `services/control_panel/app_login/<app_instance_id>` | exec_tx 主键版本 | 卸载不自动删除；读为缺省关 |
| App 外部账号绑定 | CP | `services/control_panel/app_identities/<app_instance_id>/<digest>` | Create 防重；更新 CAS | 保留；账号删除后 `issue` 拒绝 |
| OAuth 外部主体与本地账号登录绑定（§9.3） | CP | 本 Zone 的受信来源、稳定上游主体 → 本地 user_id | 一个已绑定的上游主体应明确指向一个本地账号，重复绑定操作幂等 | 解除登录绑定不改写本地账号 DID 或外部 App 邀请的收件人 |
| Zone SSO 设置 | CP | `system/sso/settings` | 覆盖写 | — |
| federation consent | CP（canonical 侧） | `users/<id>/federation_consents` | 覆盖写 | 用户撤回即删 |
| session family | verify-hub | `data/var/verify-hub/sessions.db` | 行级 CAS | refresh 到期 / 绝对期限 / 撤销即删 |
| 浏览器 pending（SSO、DID） | CP 内存 | nonce / state | 单次取出 | 60 秒 / 10 分钟 |
| 联合 code | canonical verify-hub 内存 | code | 单次 | 60 秒 |
| AIWS 入口 | AIWS `local.sqlite` | `share_entries.entry_id` | 主键 | 关闭保留 |
| AIWS grant | AIWS `local.sqlite` | `(subject, scope)` | 主键 | revoke 删除 |
| Session 成员与邀请 | msg-center 群存储 | 现有 | 现有 epoch | 现有 |
| jump 偏好 | jump 页面 localStorage | `current_zone_hostname`、`then`（ask / browser / client） | — | 可丢失 |

编排：专属邀请创建依次提交“账号”（若新建）→“邀请记录”→“资源邀请”（msg-center），每步幂等（以 `invite_id` 为关联键，重复提交跳过已完成步骤）；资源邀请失败时邀请记录保留 `resource_state:"pending"`，可经 `user.exclusive_invite.retry_resource` 重试；身份创建本身不授予资源权限。

## 13. 已知风险与限制

- 管理员不能一键关闭全 Zone 匿名访问；Guest 只有资源级 `guest:` 主体（D-8）。
- canonical logout / 改密不传播，联合会话最长 30 天（Q-04）。
- 账号停用、来源撤销、logout 后旧 access 最长残留 15 分钟（D-5）。
- verify-hub 单实例，迁移或恢复后全部重新登录（D-6）。
- 登录 nonce 防重放缓存在内存，重启后丢失。
- App 登录码的“已兑换”标记在 verify-hub 内存与 CP 记录各一份：verify-hub 重启后，同 nonce 的幂等重试会得到 `consumed`（需重新领 code），不会重复签发。
- `allowed_clients` 不能区分系统 SPA：Message Hub、Desktop、AI Workspace 的 `appid` 都是 `control-panel`（扩展 TODO D-4）。
- 外部访客依 §8.5 获得目标专用会话。客服本地凭据走 §5.6。

### 登录请求方展示

登录页通过公开 CP RPC `auth.describe_target {redirect_url}` 获取 `{target, display_name}`。
CP 与 `auth.login` 共用 redirect URL 校验和网关路由解析；`target` 是结构化的
`AuthTarget`（App 的 `app_instance_id` 或 System 的 `service_id`）。App 名称取安装
规格的 `app_doc.show_name`，缺失时显示 appid；系统入口使用服务展示名。
前端解析失败时隐藏请求方，不从域名片段推断应用或用户名。此接口仅提供展示信息，
不签发 token；提交登录时仍重新解析和校验目标。
