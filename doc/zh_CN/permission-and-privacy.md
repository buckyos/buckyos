# 权限与隐私

这篇讲 BuckyOS 怎样回答两个问题：一个请求是谁发的、能不能做；用户的数据放在哪里、谁能读到、哪些会离开 Zone。读者是要在 BuckyOS 上写应用、写系统服务，或者要评估一个 Zone 安全性的工程师。读完你会知道：Zone 里有哪几类身份，verify-hub 怎样签发和刷新会话令牌，RBAC 策略从哪里来、怎样生效、有多少延迟，所有者、普通用户、Agent、应用和设备的权限差在哪里，以及用户数据在 Zone 内外的边界。BuckyOS 的身份、登录和 RBAC 以本文为准，其它文章只写和自己有关的部分。

## 整体思路

Zone（用户拥有的一组设备组成的逻辑云）里的每个请求，最终都要回答四个问题：

- 谁在操作：请求代表哪个用户、设备或 Agent（`sub`，代码里常叫 userid）；
- 通过什么在操作：哪个应用实例或系统服务（会话的目标，target）；
- 操作什么资源：一个资源路径，例如 `obj://config/users/alice/profile`；
- 做什么动作：`read`、`write`、`create`、`delete`、`list`、`subscribe` 等。

BuckyOS 把这件事分成三层：

1. 身份凭据：verify-hub（统一登录和签发会话令牌的内核服务）签发的会话令牌，是一个 JWT。
2. 信任根：每个服务持有一组受信公钥（verify-hub、所有者和本机设备的公钥，来自 Zone 的启动配置），在本地验签，不需要每次回问 verify-hub。
3. 授权：先由 RBAC（基于角色的访问控制）做粗粒度判断，再由各服务按自己的数据模型做细粒度判断，例如文件的路径 ACL、工作区的成员关系。

```mermaid
sequenceDiagram
    participant C as 客户端或服务
    participant V as verify-hub
    participant S as 目标服务
    C->>V: 登录（口令、签名断言、邀请、OAuth……）
    V-->>C: 会话令牌（15 分钟）+ 刷新令牌（7 天）
    C->>S: 请求，附带会话令牌
    S->>S: 用受信公钥验签，检查目标、用途、Zone
    S->>S: RBAC：应用维度 AND 用户维度
    S->>S: 服务自己的 ACL
    S-->>C: 结果
```

RBAC 策略本身是 system-config（Zone 的 KV 真相源）里的数据，由调度器根据 Zone 的当前状态生成。新建用户、安装应用、创建 Agent 都会改变授权结果，不需要手工维护规则。

## 身份：Zone 里有哪几类主体

| 主体 | 标识 | 私钥在哪里 | 怎样得到会话 |
| --- | --- | --- | --- |
| 所有者 | 所有者 DID；RBAC 里的 `root` | 所有者自己保管，不进入 Zone 的存储 | 不直接登录；所有者日常使用激活时创建的管理员账号 |
| 用户（Admin、User、Limited） | `user_id`，账号记录在 `users/<user_id>/settings` | 一般没有，用口令或外部身份登录 | 口令、OAuth、DID 联合登录、邀请 |
| 外部访问者（External） | 一个 DID，本 Zone 没有它的账号 | 在它自己的 Zone 或身份提供方 | DID 联合登录、跨 Zone 断言、访问邀请 |
| 匿名访问者 | 无 | 无 | 不需要会话，只能访问公开内容 |
| 设备 | 设备名与设备 DID | 设备本地磁盘 | 用设备私钥签登录断言 |
| 系统服务 | `system:<service_id>` | 无，借用所在设备的私钥 | 设备为它签一次性的登录断言 |
| 应用 | `app:<app_id>`，实例是 `<app_id>@<owner_user_id>` | 无，借用所在设备的私钥 | 同上，会话主体是应用的安装者 |
| Agent | Agent DID | 创建时生成，公钥写在 Agent 的 DID 文档里 | 用 Agent 私钥签登录断言 |

DID 和 DID 文档怎样解析和验证，见 [协议层：自由互联网](protocol-open-internet.md)。

`root` 不是一个能登录的账号。`users/root/settings` 只标记 Zone 的所有者，verify-hub 拒绝为 `root` 签发任何会话。需要最高权限的操作，例如改写 Zone 的启动配置，靠所有者私钥直接签名。所有者日常使用的是激活时创建的第一个管理员账号，它的 `user_id` 记在 `system/zone_owner_user_id`。所有者忘了这个账号的口令时，也靠所有者私钥：签一份一次性的 sudo 声明交给 verify-hub 的 `sudo_by_jwt`，换到 sudo 会话后把口令改回来，不需要旧口令（见下文“sudo：短时提权”）。

### 会话令牌里有什么

verify-hub 用自己的私钥（保存在 system-config 的 `security/verify-hub/key`）签发令牌，JWT 头里的 `kid` 是 `verify-hub`。服务关心的 claims 有：

| claim | 含义 |
| --- | --- |
| `iss` | 固定为 `verify-hub` |
| `sub` | 主体：`user_id`、设备名或 Agent DID；External 的 `sub` 是它的 DID |
| `principal_kind` | `user`、`device`、`app`、`system`、`agent` |
| `target_kind` 及目标字段 | 应用目标带 `appid`、`app_instance_id`、`app_owner_user_id`；系统目标带服务 ID |
| `token_use` | `session`（会话令牌）或 `refresh`（刷新令牌） |
| `zone` | 签发它的 Zone 的 DID |
| `auth_method` | 登录方式，如 `password`、`oauth`、`did_federation` |
| `restricted`、`scopes` | 受限会话的上限，见下文 |
| `external` | 主体是 External |
| `sudo` | 提权会话 |
| `exp` | 过期时间 |

服务在 `BuckyOSRuntime` 里验签（`verify_trusted_session_token`），除了签名和过期时间，还检查令牌的签发者和用途；带 `zone` 的令牌必须是本 Zone 签发的，所以一个 Zone 的令牌拿到另一个 Zone 无效。

目标是令牌的一部分。用户登录某个应用得到的令牌只对这个应用实例有效，应用不能拿它冒充 Control Panel（系统控制面板服务）；`verify_token` 接口也会核对调用方期望的目标。

### 令牌对与刷新

一次登录得到一对令牌：会话令牌 15 分钟，刷新令牌 7 天。同一次登录派生出的所有令牌叫一个会话族（family），记录在 verify-hub 本地的 `data/var/verify-hub/sessions.db`，库里不存令牌明文。

- 每次刷新都会换一对新令牌，旧的刷新令牌作废。被换掉的刷新令牌在 35 秒内再次出示，返回同一对新令牌，用来容忍网络重试；超过这个时间再出示，视为令牌被盗用，整个会话族立即撤销。
- 每次刷新都会复核：账号是否仍是 Active，账号类型有没有变化，邀请等来源是否仍然有效，应用是否仍对这个用户开放。复核只会收窄权限，不会放宽：用户被降为 Limited 后，下一次刷新就变成受限会话；被升级后，要重新登录才能得到新权限。
- 经 DID 联合登录或跨 Zone 断言建立的会话族，最长 30 天，到期必须重新登录。
- 账号被停用、邀请被撤销或用户登出后，已经签出的会话令牌还能用到自己过期，最长约 15 分钟。

verify-hub 是单实例服务，`sessions.db` 只在它所在的节点上，不在多个 OOD 之间同步。库用 WAL 模式，提交时不单独等待写盘，所以磁盘繁忙时刷新也不排队；代价是掉电可能丢掉最后几次刷新，持有这些新刷新令牌的一方下次刷新会被拒绝，需要重新登录（系统服务用设备私钥自动重新登录）。

### 登录方式

| 方式 | 适用于 | 要点 |
| --- | --- | --- |
| 口令 | Zone 账号 | 服务端只保存浏览器算出的口令摘要。登录时提交摘要加时间戳 nonce 再求摘要的结果。nonce 使用 Unix 毫秒，与 verify-hub 的时间最多相差 8 小时，只能用一次 |
| 签名登录断言（`login_by_jwt`） | 设备、系统服务、应用服务、Agent | 由设备私钥、Agent 私钥等受信密钥签名的短期 JWT，每份只能用一次 |
| 专属邀请 | 管理员预先建好的账号 | 邀请链接里带一次性秘密，可撤销、可重发 |
| 自助注册 | 通过开放分享入口来的访客 | 只在分享入口允许时可用，只能建 Limited 账号，按来源地址和全 Zone 双重限速 |
| 外部 OAuth（如 Google） | 绑定了外部账号的 Zone 账号；受邀的外部访问者 | 来源由管理员在 SSO 设置里登记；绑定账号得到普通会话，受邀者得到 External 会话 |
| DID 联合登录 | 另一个 Zone 的用户 | 浏览器跳到用户的归属 Zone 确认身份，归属 Zone 签发 60 秒、一次性、带 PKCE 的 code，由本 Zone 的 verify-hub 兑换 |
| 跨 Zone 断言 | 另一个 Zone 的服务代表它的用户或 Agent | 见下文“跨 Zone” |
| 应用代登录 | 应用为它自己的外部客户登录 | 应用从 Control Panel 领取一次性登录码，换成一个 Limited 账号的会话 |

Zone 的 SSO 设置保存在 `system/sso/settings`：可以登记 OAuth 来源，可以关闭自助注册和 DID 登录。

打开资源邀请（`/sso/share/<invite_id>`）时，先核对邀请人、访问地址和权限。来自其他 Zone 的访客可以用自己的 DID 前往归属 Zone 验证。邀请页标出的密码登录入口只验证该 Zone 的账号。登录失败时，页面不会说明用户名是否存在。邀请允许 DID 登录时，可以返回原邀请改用 DID。

验证身份后回到邀请页，仍需本人确认接受。已有可用身份的访客直接确认，有多个身份时先选一个。定向邀请的受邀 DID 不能修改，服务端会检查身份及其绑定关系。提交结果不明时，页面保留所选身份，由访客决定是否重试。过期、撤销或不可用的邀请不能在此页面接受。

用户在 Desktop（WebUI）里打开一个应用时，Control Panel 用用户当前的会话为这个应用实例换发一份新的会话（`delegate_user_session`）。换发同样要经过应用可用性检查。

### sudo：短时提权

敏感操作需要 sudo 会话。用户重新输入口令，verify-hub 签发一个带 `sudo: true` 的会话令牌，默认 3 分钟，最长 30 分钟，没有刷新令牌，可以用 `aud` 限定用途。RBAC 判断时，用户本身的权限不够，才再用 `su_<user_id>` 这个主体判断一次。Limited 账号不能 sudo。

所有者账号还有一条不用口令的路（`sudo_by_jwt`）：钱包用所有者私钥签一份声明，`iss` 为 `root`、`purpose` 为 `sudo`、`sub` 是 `system/zone_owner_user_id`、`zone` 是本 Zone 的 DID、`appid` 是要用的目标，有效期不超过 5 分钟，`jti` 只能用一次。verify-hub 用 ZoneDocument 里的所有者公钥验签，核对这些字段后签发同样的 sudo 会话（登录方式记为 `assertion`）。它只给所有者账号：别的账号、别的 Zone、设备签的声明都被拒绝；`login_by_jwt` 也不接受这种声明。钱包用它在所有者忘了口令时，把口令改成钱包密码。

现在需要 sudo 的例子：在 Control Panel 里安装、升级、回滚、卸载应用（还要求是 Zone 管理员）；修改密码（改自己的；管理员替别人重设也要 sudo，但谁都不能改所有者账号的口令，只有所有者自己能改）；修改 Zone 域名；在 Files 里访问“这台电脑”的宿主机文件或挂载本机目录（只对 Zone 所有者开放）；写入 `system/buckyos_dev_config`。

Desktop 的「终端」仅向 Zone 所有者本人开放。Control Panel 逐次校验用户会话和当前所有者账号。Windows 桌面版在运行 BuckyOS 的交互账号下打开 PowerShell，Linux 使用激活时选定的宿主账号，macOS 使用运行服务的普通账号。终端里的命令能以该账号的权限修改宿主机。关闭窗口保留进程，要结束本机 Shell 请关闭对应标签。

通过 Agent Daemon 接入的设备只提供逐条命令诊断。Control Panel 复核设备授权，由已绑定且有执行权限的 Agent 服务直接提交命令。浏览器拿不到 Agent 凭据。标签布局保存最近的操作标识，执行器按原有保留规则管理命令结果。设备撤权、接入凭据重签或绑定失效后，须重新选择设备新建标签。

### 受限会话

Limited 账号和 External 的会话带 `restricted: true` 和一组 `scopes`。服务默认拒绝受限会话（`session_kind_not_allowed`），只有显式开放的方法才接受，开放时要求对应的 scope：

| scope | 开放的内容 |
| --- | --- |
| `account_self` | 本人的设置（只读）、资料、通讯录、改口令、桌面状态 |
| `msg_group` | 消息中心的群和会话 |
| `aiworkspace` | 被授权的 AI 工作区 |
| `homestation` | HomeStation 的读取和评论 |
| `aicc` | AI 调用、本人额度 |
| `msg_inbox` | 只用于跨 Zone 投递消息 |
| `aiworkspace_list` | 只用于跨 Zone 查询该 DID 加入的 AI 工作区 |

Limited 会话带前五项。普通 External 登录带 `msg_group`、`aiworkspace`、`homestation`。跨 Zone 断言签发的会话按目标服务限定范围。system-config 只允许受限账号读本人的 `settings`、读写本人的 `profile`，External 什么都读不到。受限会话换发到应用时，上限随之继承。

### 网关在登录里的角色

对应用的域名（`<app>.<zone>`），网关（见 [内核：cyfs-gateway](kernel-gateway.md)）只确认浏览器带着这个应用的登录态，规则是 `src/rootfs/etc/boot_gateway.yaml` 的 `check_oauth`：允许匿名访问的应用直接放行；其他应用要求 Cookie `buckyos_session_token` 是 verify-hub 签发的普通用户会话（`principal_kind` 为 `user`、`token_use` 为 `session`、不是 sudo），而且目标正是这个应用实例（`appid`、`app_instance_id`、`app_owner_user_id` 都要对上），否则重定向到 `https://sys.<zone>/login?redirect_url=...`，登录后回到原页面。

网关不做 RBAC，`/kapi/<service>` 等服务路径原样转发，权限在服务内判断；按应用屏蔽服务的 `block_services` 名单目前总是空的。网关会删除外部请求里伪造的 `X-Cyfs-Rtcp-Device` 等头，只有经 rtcp（见 [rtcp：基于 DID 的 TLS](rtcp.md)）隧道进来的流量才由网关写入真实的对端设备。

### 应用可用性：谁能登录一个应用

应用可用性（Desktop 里应用设置的“访问范围”）回答“这个用户能不能发现、登录并使用这个应用实例”，在 verify-hub 签发和刷新令牌时检查：

- 应用的安装者总是可以使用；安装者和使用者都必须是 Active 账号。
- 其他人默认不能使用。安装者可以按用户、按用户类型组（`admins`、`users`、`limited`）、按管理员维护的系统用户组（`group:<id>`）放行或拒绝；精确到用户的规则优先。
- 放行 `guest` 组表示允许匿名访问，网关对这个应用不再要求登录。
- 策略保存在 `services/control_panel/app_availability/policies/<app_instance_id>`，每次修改另记一条审计。
- 消息中心、HomeStation 等内置系统应用对所有有效账号开放。

### 跨 Zone

两个 Zone 之间有两条路径，都遵守“令牌不跨 Zone”：对方 Zone 的令牌只在对方 Zone 有效。

- 浏览器里的 DID 联合登录（见上表）。归属 Zone 在用户同意后记下同意记录（`users/<id>/federation_app_consents`），交给对方的资料只有 DID、显示名和头像。
- 服务之间的跨 Zone 断言。来源 Zone 的服务用本节点设备私钥签一份断言：“设备 D 代表主体 P，要访问目标 Zone 的服务 S”，有效期不超过 60 秒。目标 Zone 的 verify-hub（`login_by_cross_zone_assertion`）先检查设备能否代表这个主体（主体自己签的、主体文档列出了这台设备，或设备属于主体的归属 Zone），再签发本 Zone 的会话。目标服务白名单包括 `msg-center`、`homestation`、`aiworkspace` 和 `aicc`。前三个使用 External 会话，其中 `aiworkspace` 只开放 `aiworkspace_list`。工作区首页按用户保存的 DID 登录授权查找其他 Zone，由对方核对当前成员资格。打开工作区时仍需在对方 Zone 登录。`aicc` 只给对方 Zone 里已经绑定了本 Zone 账号的 DID 签账号会话，而且只开放 `aicc`。经 rtcp 隧道来的请求，还要求隧道对端设备和断言里的设备属于同一个 Zone。

## 授权：RBAC

### 模型

RBAC 基于 Casbin，策略由两种行组成：

```text
p, <主体或角色>, <资源模式>, <动作>, allow|deny
g, <主体>, <角色>
```

- 资源模式可以带变量。变量名和规则的主体同名时，会绑定到发起请求的主体。例如 `p, users, obj://config/users/{users}/*, read, allow` 让 `bob` 只能读 `obj://config/users/bob/*`。应用和系统服务的主体带前缀（`app:`、`system:`），变量同样能绑定。
- 动作可以写成正则（`read|write`），`all` 匹配任何动作。
- 规则按出现的先后排优先级，第一条匹配的规则决定结果；一条都不匹配就拒绝。所以显式的 `deny` 写在前面。

一次判断要过两关：先用目标（`app:<app_id>` 或 `system:<service_id>`）判断一次，再用 `sub` 判断一次，两次都通过才放行。会话带 sudo 且用户本身不通过时，再用 `su_<user_id>` 判断。这就是“双主体取交集”：权限很大的系统应用，不能让普通用户越过自己的权限；管理员用一个普通应用，也拿不到系统级权限。

资源用统一的对象 URL 表示。常见的资源前缀有：

| 资源 | 例子 |
| --- | --- |
| system-config 的键 | `obj://config/users/alice/profile` |
| 文件系统（DFS） | `obj://dfs/<path>`，和 `cyfs:///<path>` 是同一个资源 |
| 应用对象桶 | `obj://bucket/user/<app_id>/<owner>/<name>/<key>` |
| 消息中心 | `obj://msg-center/inbox/<addr>`、`obj://msg-center/owners/<did>/contacts` |
| AI 工作区、HomeStation | `obj://aiworkspace/<ws_id>`、`obj://homestation/home/<user>` |
| Agent 自己的对象 | `obj://<agent-host>/...` |
| 节点上的命令执行器 | `obj://node/<node_id>/executor/<profile>` |

同一资源的不同写法在判断前先归一（`ObjectUrl::rbac_resource_key`），换个写法不能扩大权限；URL 里的查询参数不参与判断。

### 策略从哪里来

完整策略由两部分拼成：

1. 内置默认策略：`src/kernel/buckyos-api/src/rbac_config.rs` 的 `DEFAULT_RBAC_MODEL` 和 `DEFAULT_RBAC_POLICY`，表达稳定的角色权限，随二进制升级。
2. 动态尾部：system-config 的 `system/rbac/policy`，由调度器（`update_rbac`）根据 Zone 的当前状态重新生成，只写真实主体属于哪个角色，以及少量必须精确到个体的规则。

调度器生成的内容包括：

- 每个 Active 账号按类型加入 `admin`、`users` 或 `limited`，同时生成 sudo 主体 `su_<user_id>`（Admin 加入 `su_admin`，User 加入 `su_users`）；账号所在的系统用户组生成 `group:<id>`；
- OOD（承载核心服务的节点）加入 `ood`，普通服务节点加入 `node`；
- 系统服务一律加入 `kernel`（见下文“角色”），应用加入 `app`；
- 每个 Agent 一组精确规则：它自己的邮箱、自己的对象、自己的配置子树，以及所有者对它的对象的只读权限；
- 节点命令执行器授权给哪些 Agent。

在本机开发 Zone 上读到的动态尾部开头是这样的：

```text
g, alice, users
g, su_alice, su_users
g, devtest, admin
g, su_devtest, su_admin
g, ood1, ood
g, system:verify-hub, kernel
g, app:text-editor.buckyos.bns.did, app
```

不要手工改 `system/rbac/policy`：调度器每一轮都会按 Zone 状态重新生成它。

### 角色

| 角色 | 是谁 | 权限 |
| --- | --- | --- |
| `root`、`su_admin` | 所有者；管理员 sudo 后 | 全部资源 |
| `admin` | 管理员账号 | 读系统配置和启动信息，管理本人数据，改 AI 设置、发布者信任等少数 Zone 级设置；可以列出、读取和管理所有应用对象桶，但不能写入或删除别人的桶 |
| `users` | 普通账号 | 读写本人的配置子树、本人的消息、本人的 HomeStation；读服务信息 |
| `su_users` | 普通账号 sudo 后 | 不带额外策略 |
| `limited` | Limited 账号 | 只能读本人设置、读写本人资料和通讯录、使用 AI |
| `group:<id>` | 系统用户组 | 不带策略，只作为应用可用性和资源授权引用的标签 |
| `kernel` | 内核服务 | 全部资源，少数所有者专属记录除外 |
| `system`、`frame` | 系统服务、框架服务 | `system` 除安全相关路径外全部；`frame` 只到自己的服务配置和全局只读 |
| `app` | 应用 | 只到自己的配置子树和自己的对象桶 |
| `agent`、`agent_runtime`、`agent_read_write`、`agent_read_only` | Agent 及其运行时 | 见下文“Agent” |
| `ood`、`node` | 设备 | 见下文“设备的权限” |

管理员的日常账号权限有限：它不能改 RBAC 策略本身，也不能读别人的配置；建用户、改类型、改口令都通过 Control Panel 的业务方法，由 Control Panel 校验后以服务身份写入。需要更大权限时用 sudo。

调度器目前把 `services/` 下登记的系统服务一律当作内核类服务，在动态尾部里放进 `kernel` 组。所以在现在的部署里，消息中心、AI 工作区、HomeStation 等框架服务实际持有 `kernel` 的权限，默认策略里为 `frame`、`system` 准备的更窄规则实际不起作用：`frame` 组里那几条显式拒绝，在 `kernel` 组里也同样存在。

### 生效与延迟

每个服务进程在 `BuckyOSRuntime` 里维护一个 RBAC 判断器，策略文本变化时才重建。策略经 system-config 客户端读取，`system/rbac/` 和 `services/` 前缀的键缓存 10 秒。

- 新授予的权限几乎立即生效：判断失败时，进程会作废缓存、重读一次策略再判断，这种强制重读整个进程每秒最多一次。
- 撤销的权限最长约 10 秒后生效：缓存过期之前，旧策略里的允许仍然有效。
- 账号停用对令牌的影响见前文：新登录和刷新立即被拒，已签出的会话令牌最长残留约 15 分钟。

受信公钥在服务启动时从启动配置读取，之后在保活循环里刷新；Zone 的启动配置变化（例如 verify-hub 换了密钥）后，服务要刷新或重启才认新密钥。密钥轮换目前不支持。

### RBAC 之后：服务内的判断

RBAC 只回答“这类主体能不能碰这类资源”。RBAC 拒绝，服务不再往下判断；RBAC 放行，不等于服务放行。各服务还有自己的规则：

- nfs-server（文件服务）按路径 ACL 判断，见下文“隐私”；
- 应用对象桶按桶的授权和 `bkt_` 开头的能力令牌判断；
- 消息中心把邮箱和通讯录绑定到令牌的主体，Agent 只能读所有者的会话；
- AI 工作区按工作区的成员、邀请和授权判断；
- HomeStation 按每篇内容的受众判断（见 [协议层：(Agent) Content Network](protocol-content-network.md)）。

有两个内核组件不经过上面这套检查：kevent（内核事件通知）的 HTTP 入口 `/kapi/kevent/*` 不要求令牌，kmsg（内核消息队列）不检查调用方的令牌和权限；经 Zone 的对外入口也能访问它们。所以事件和队列消息里不放敏感数据，见[内核流程：kevent 与 kmsg](flow-kevent-kmsg.md)。

> **规划：** 事件订阅按对象授权，`read` 不包含 `subscribe`。对[桶内对象变化](flow-kevent-kmsg.md#代码里的其它使用者)，首期应用只能订阅当前用户在本应用 `user` 桶中的精确键。服务端对该键同时核对 `subscribe` 和 `read` 权限，无需整桶列举权。仅凭分享链接、桶令牌或其他应用授予的读权不能订阅。

## 用户类型的权限差异

| | Admin | User | Limited | External | 匿名 |
| --- | --- | --- | --- | --- | --- |
| 账号记录 | 有 | 有 | 有 | 无 | 无 |
| RBAC 角色 | `admin` | `users` | `limited` | 无 | 无 |
| 会话 | 普通 | 普通 | 受限，五个 scope | 受限，按登录方式和目标限定 scope | 无 |
| sudo | `su_admin`，全部资源 | `su_users`，无额外权限 | 不能 | 不能 | 不能 |
| 管理用户、安装应用 | 可以 | 不可以 | 不可以 | 不可以 | 不可以 |
| 能用哪些应用 | 自己装的，加上别人放行的 | 安装者放行的 | 安装者放行的 | 被邀请的 | 允许匿名的 |

External 和匿名访问者不进入任何 RBAC 组，它们能做的事完全来自资源方的授权：被邀请进的群、被授权的工作区、公开的内容。

账号由 Control Panel 管理：只有 Admin 和所有者能建用户，运行期只能直接建 User 和 Limited，Admin 由已有账号改类型得到；用户名不可改，也不会被复用。删除是软删除，账号状态改为 `Deleted`。非 Active 的账号（停用、封禁、删除、待激活）不会被调度器放进任何 RBAC 组，也不能登录或刷新令牌。删除账号不会删除它在磁盘上的文件和应用数据，也不会通知应用。

## 设备的权限

每台设备有自己的密钥对和 DID 文档，设备文档由所有者签名，写在 system-config 的 `devices/<name>/doc`。设备用私钥签登录断言换取会话；从 Zone 移除的设备不能再登录或刷新。

- OOD 加入 `ood` 组，拥有全部资源；调度器以 OOD 的身份写 `system/rbac/policy`。普通服务节点加入 `node` 组，默认只能读取 Repo 发布的扩展工具包。
- node-daemon 也可以用设备私钥签的引导断言访问本机 system-config，启动完成后只剩读取和更新本机设备文档、设备信息的能力，见[内核：system-config](kernel-system-config.md)。
- 在文件服务里，设备和系统服务的会话被当作受信主体，拥有全部路径的管理权限。
- Agent 能否在某个节点上执行命令，由管理员在 Desktop 的“设置 > Agent 运行环境 > 节点”里把节点开放给 Agent 并选择授权范围，调度器据此生成精确到“哪个 Agent、哪个节点、哪种操作”的规则。

> **规划：** 把客户端设备（手机、笔记本）和传感器也作为权限主体，成为用户、应用之外的第三个判断维度：客户端设备的权限不超过它的主人，传感器只能上报自己的事件。目前它们在 RBAC 里没有角色。

## 应用和 Agent 能碰到哪些数据

### 应用

- RBAC 的应用维度把应用限制在自己的范围：只能读写 `users/<任意用户>/apps/<自己>/` 下的设置和状态，只能读自己的 spec，只能访问 `obj://bucket/user/<自己>/` 下的对象桶。和用户维度取交集后，应用 X 为用户 U 工作时，只能碰到 U 名下属于 X 的部分。
- 容器里的应用只有自己的数据目录可写：容器内是 `/opt/buckyos/data/home/<owner_user_id>/.local/share/<app_id>/`，对应宿主机 `$BUCKYOS_ROOT/data/home/<owner_user_id>/.local/share/<app_id>/`。应用在清单里声明的额外挂载必须落在 `$BUCKYOS_ROOT` 之内，默认只读，显式写 `rw` 才可写。
- 应用后端代表用户调用系统服务时，应当转发用户的会话令牌，而不是用自己的服务身份。这是约定，系统不强制；用错会导致越权或误拒。
- 文件服务对应用的态度分两种。应用用自己的服务身份访问文件，路径 ACL 不给任何权限，只有分享相关的方法（`share.*`）接受它代用户操作。应用的网页前端带着用户在这个应用里的会话访问文件时，按用户本人的路径 ACL 判断，应用维度不再收窄。
- 应用在 `AppDoc` 里声明需要的权限（`src/kernel/buckyos-api/src/permission.rs`），安装时由管理员批准，批准结果写进应用的 spec。目前真正被检查的声明有：`user/home`（决定 Agent 容器能否挂载所有者的 home）、`msg-center/notify`（给用户发系统通知）、`sso/share/directed` 和 `sso/share/open`（应用能否向别的 Zone 的人分享资源）。

> **规划：** `permission.rs` 里定义的其他权限项，例如访问公网（`wan`）、访问局域网（`lan`）、访问 IoT 设备、定位，目前只是声明，还没有对应的限制。

### Agent

Agent 有自己的 DID 和密钥，由一个运行时应用实例承载（AgentSpec 把 Agent 绑定到这个实例）。创建 Agent 时选择授权模式，保存在 `AgentSpec.permission_mode`，Agent 自己不能修改：

| | 读写模式（默认） | 只读模式 |
| --- | --- | --- |
| 应用维度角色 | `agent_read_write`、`agent_runtime`、`agent` | `agent_read_only` |
| 能做什么 | 和所有者本人一样，只排除所有者专属的几类记录（所有者操作记录、资源绑定、对象别名的写入） | 只能 `read`、`list`、`query`、`subscribe` |
| 原始凭据 | 能读到所有者能读到的 | 拒绝读取 `users/<user>/settings`（含口令摘要）、Agent 私钥和 `security/*` |
| 容器里所有者的 home | 读写挂载 | 只读挂载 |
| 自己的 AgentRoot | 读写 | 读写 |

Agent 的运行时代表所有者调用系统服务，RBAC 的用户维度就是所有者本人，所以两种模式都不会超出所有者自己的权限。只读模式仍然保留 Agent 运行所需的写入：自己的状态上报、自己邮箱的收发、AgentRoot（`data/home/<owner>/agents/<agent_id>/`）里的会话、任务和记忆。

另外，所有者可以读取自己 Agent 的全部对象（`obj://<agent-host>/*`），别的用户默认不行；在消息中心里，Agent 有自己的邮箱，可以只读地观察所有者的会话和通讯录。Agent 也可以运行在宿主机上（Host runtime，由节点管理员开启），这时它受宿主机进程的文件权限约束，没有容器的只读挂载隔离。

## 隐私

BuckyOS 的出发点是用户自己拥有存放数据的设备。隐私边界因此分成两层：数据有没有离开用户自己的 Zone；在 Zone 内部，谁能读到谁的数据。

### 数据放在哪里

账号、资料、DID 文档、应用和 Agent 的 spec、RBAC 策略和服务密钥都在 OOD 上的 system-config 里；口令只保存客户端算出的摘要，所有者私钥不在 Zone 里。其余数据在 `$BUCKYOS_ROOT` 下：个人文件在 `data/home/<user>/`（由 nfs-server 提供），公开目录在 `data/srv/publish/`，应用数据在 `data/home/<owner>/.local/share/<app_id>/`，Agent 的会话、记忆和工作区在 `data/home/<owner>/agents/<agent_id>/`，登录会话族在 `data/var/verify-hub/sessions.db`；应用对象桶在 NamedStore（按对象 ID 保存命名对象的存储）里；消息、AI 工作区、HomeStation 内容在各服务自己的存储里。

这些都在 Zone 自己的设备上。系统不对磁盘上的数据另做加密，保密依靠对设备的物理控制和上面描述的访问控制。完整的目录清单见[路径与端口](../../sdk/zh_CN/enterprise/paths-and-ports.md)。

### Zone 内谁能读

- 本人：自己的配置、文件、消息、工作区、应用数据。
- Zone 所有者：在文件服务里拥有所有路径的管理权限，包括其他用户的 home；sudo 后是 `su_admin`，可以访问全部资源。在一个多用户的 Zone 里，所有者是被信任的一方。
- 管理员：可以管理账号，可以列出和读取所有应用对象桶，但日常账号不能读别人的配置和文件；sudo 后与所有者相同。
- 其他用户：只能看到明确分享给自己的内容。文件的路径 ACL 可以授予某个用户（`user:<id>`）、所有登录用户（`zone_users`）或任何人（`public`，只读）；授权沿目录树向下继承，可以在某一层截断。看不见的路径和不存在的路径返回同样的结果，不能借此探测文件名。
- 系统服务：持有 `kernel` 权限，技术上能访问全部数据。

### 什么会离开 Zone

用户的数据默认只在 Zone 内。下面这些途径会让数据离开 Zone 或被 Zone 外的人看到，除 DID 文档和公开资料外都要所有者或用户的动作才会发生：

- DID 文档：所有者、Zone、设备的 DID 文档是公开的，其中有公钥和访问 Zone 所需的信息（见 [协议层：自由互联网](protocol-open-internet.md)）。
- 公开资料：用户资料里公开的字段，包括显示名、头像，以及简介、邮箱、电话等填过的内容，由 Zone 的 DID 解析服务按 `user` 类型发布，任何人知道 DID 就能读到，不用登录。资料带逐字段的隐私设置，没设置的字段默认公开；目前还没有修改隐私设置的界面，所以填过的字段都会公开。别的 Zone 替自己的用户取来时只保留已知字段，不带邮箱、电话这类附加字段。
- 公开目录：`public.<zone>` 匿名提供 `srv/publish` 下的文件，这个目录的 ACL 不能收窄。
- 分享链接：在 Files 里分享文件或文件夹，得到 `share.<zone>/s/<token>` 形式的链接。分享的是创建时的快照，之后改原文件不会影响链接。链接可以设口令、有效期、是否允许下载，可以随时停止；输错口令有频率限制；访问记录保留 90 天。服务端只保存令牌和口令的摘要。
- 在“应用服务 → 我上架的包”里主动创建安装链接后，任何持有链接的人都能查看该版本的包信息并下载安装包。转发链接也会转交这个权限。链接默认 7 天后过期，还可以选 1 天或 30 天。撤销、到期或下架后，新请求会被拒绝。已经取得的包无法收回，安装仍需接收方授权。
- 公开对象：系统服务可以把对象登记为公开，任何人按对象 ID 经 `/ndn/` 读取；也可以凭 `bkt_` 能力令牌读取指定对象（见 [CYFS 协议：新的 Content Network](cyfs-protocol.md)）。
- HomeStation 发表的内容：按受众（公开、关注者、好友、联系人分组、指定 DID）投递到其他 Zone（见 [协议层：(Agent) Content Network](protocol-content-network.md)）。
- 邀请：AI 工作区和群可以发出定向邀请（指定一个 DID）或开放邀请，可以设有效期和人数上限，工作区还可以允许匿名访客。受邀者的会话只对这个资源有效。其他 Zone 的 DID 被工作区的组直接列为成员时，不用邀请：他从工作区页面用 DID 登录，工作区当场以所有者的名义给他发定向邀请并接受，得到的同样是只对这个工作区有效的会话；移出组后会话失效。
- 允许匿名访问的应用：安装者放行 `guest` 后，任何人都能打开这个应用。
- 跨 Zone 通信：发给其他 Zone 的消息、群同步、跨 Zone 登录时交出的 DID、显示名和头像。
- AI 调用：使用云端模型时，提示词和附件会发给所配置的 Provider（提供模型调用的服务方）；只用本地模型时不出 Zone。AICC（Zone 统一的 AI 调用入口）的用量记录只保存谁、用哪个应用、调了哪个模型、多少 token，不保存内容。
- SN（公网上的协助节点）：Zone 没有公网地址时，SN 提供 DDNS 和流量中继，能看到 Zone 的地址和流量元数据。

## 对应实现

- `src/kernel/verify_hub/`：verify-hub。`main.rs` 是各登录方式、sudo、刷新与撤销；`family_store.rs` 是会话族持久化；`federation.rs` 是 DID 联合登录的 code；`directory.rs` 是读取账号与应用可用性
- `src/kernel/buckyos-api/src/verify_hub_client.rs`：verify-hub 客户端、令牌有效期常量、登录断言的生成
- `src/kernel/buckyos-api/src/app_availability.rs`：令牌 claims、应用可用性策略与判定
- `src/kernel/buckyos-api/src/app_identity.rs`：`AuthTarget`（应用目标与系统目标）
- `src/kernel/buckyos-api/src/hybrid_sso.rs`：登录方式、受限会话上限、Zone SSO 设置
- `src/kernel/buckyos-api/src/cross_zone_auth.rs`：跨 Zone 登录断言、设备代表主体的规则、目标白名单
- `src/kernel/buckyos-api/src/rbac_config.rs`：RBAC 模型、内置默认策略、策略加载
- `src/kernel/buckyos-api/src/runtime.rs`：服务侧验签、受限会话闸口、`enforce`、受信公钥刷新
- `src/kernel/buckyos-api/src/system_config.rs`：system-config 客户端的 10 秒缓存
- `src/kernel/buckyos-api/src/msg_queue.rs`、`src/kernel/kevent/src/http.rs`：kmsg 与 kevent 的入口（不做调用方鉴权）
- `src/kernel/buckyos-api/src/object_url.rs`：资源 key 归一化
- `src/kernel/buckyos-api/src/permission.rs`：应用权限声明
- `src/kernel/buckyos-api/src/agent_permissions.rs`：Agent 运行时会话校验与权限模式
- `src/kernel/buckyos-api/src/resource_share.rs`：应用的跨 Zone 资源分享
- `src/kernel/buckyos-api/src/control_panel.rs`：`UserSettings`、`UserType`、`UserState`
- `src/kernel/buckyos-api/src/nfs_copy.rs`：文件服务的令牌校验
- buckyos-base 仓库的 `src/rbac/`：RBAC 判断器与双主体判断
- buckyos-base 仓库的 `src/kRPC/src/session_token.rs`：`RPCSessionToken` 与 sudo 主体命名
- `src/kernel/sys_config_service/src/main.rs`：system-config 的验签、引导断言、受限会话闸口、资料写保护
- `src/kernel/scheduler/src/system_config_agent.rs`：`update_rbac` 生成动态策略；只把 Active 账号放进角色；网关的应用访问模式
- `src/kernel/scheduler/src/executor_auth.rs`：节点命令执行器的授权规则
- `src/kernel/node_daemon/src/app_loader.rs`：应用与 Agent 的容器挂载
- `src/rootfs/etc/boot_gateway.yaml`：网关的 `check_oauth`、受保护头、`public.<zone>`、服务路由
- `src/frame/control_panel/src/user_mgr.rs`：建用户、删用户、改类型；改密码的权限（`password_change_allowed`，所有者账号只有自己能改）
- `src/frame/control_panel/src/app_servcie_mgr.rs`、`src/frame/control_panel/src/app_installer.rs`：应用可用性策略的修改与重置
- `src/frame/control_panel/src/app_install_frontdoor.rs`：安装应用需要管理员
- `src/frame/control_panel/src/sso_entry.rs`、`sso_settings.rs`、`oauth.rs`、`federation.rs`、`exclusive_invite.rs`、`app_login.rs`、`resource_share.rs`：自助注册、SSO 设置、外部 OAuth、DID 联合、专属邀请、应用代登录、资源分享
- `src/frame/desktop/src/sso/SharePage.tsx`、`src/frame/desktop/src/auth/LoginPage.tsx`、`src/frame/control_panel/src/share_session.rs`：资源邀请的登录入口、身份确认和会话签发
- `src/frame/control_panel/src/terminal/`、`src/frame/opendan/src/service.rs` 和 `src/frame/agent_tool/src/runtime/node/diagnostic.rs` 实现终端的所有者校验、宿主账号约束与远端命令诊断
- `src/frame/control_panel/src/agent_mgr.rs`：Agent 创建时的权限模式
- `src/frame/nfs_server/src/acl.rs`、`auth.rs`、`access.rs`：文件的路径 ACL 与主体识别
- `src/frame/nfs_server/src/share/`：分享链接与公开目录
- `src/frame/homestation/src/audience.rs`：HomeStation 的受众
- buckyos-websdk 仓库的 `src/account.ts`：浏览器端的口令摘要

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [身份与权限（verify-hub / session-token / RBAC）](../../design/arch/07_identity_and_rbac.md)
- [用户生命周期与权限模型](../../design/arch/10_user_lifecycle_and_permissions.md)
- [BuckyOS Security 机制的整体设计](<../../design/arch/BuckyOS Security Arch.md>)
- [RBAC 设计与配置说明](<../../design/arch/verify-hub/BuckyOS RBAC权限设计.md>)
- [Login / AuthN / AuthZ 机制设计](../../design/arch/verify-hub/Login机制设计.md)
- [BuckyOS 设备权限思考](<../../design/arch/verify-hub/BuckyOS 设备权限.md>)
- [混合 SSO PRD](<../../design/arch/verify-hub/BuckyOS 混合SSO PRD.md>)
- [混合 SSO 技术契约](../../design/arch/verify-hub/混合SSO技术契约.md)
- [跨 Zone 登录断言契约](../../design/arch/verify-hub/跨Zone登录断言契约.md)
- [系统里的各种 login 整理](../../design/arch/verify-hub/各种login整理.md)
