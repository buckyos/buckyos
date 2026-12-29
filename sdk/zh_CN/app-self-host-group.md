# 自托管群扩展

自托管群是由群主的 Zone 托管的群。BuckyOS 的应用可以给这样的群加上业务能力：用配置建一个“客服群”或“课程群”，在群里嵌入应用自己的页面，在有人入群、发言、读消息时让应用做业务判断，用应用自己的界面收发群消息，并让应用为自己的外部客户签发登录凭据，把他们带进群里的某个对话。这篇写给想把客服、社区、课程这类业务做成群的第三方开发者，先讲自托管群是什么、扩展能做什么，再按开发流程讲每种扩展的写法、权限和调试方法。

扩展通常需要一个后台，阅读前最好了解[脚本应用](app-script-host.md)的写法，以及应用怎样拿到身份、调用系统服务（[BuckyOS Runtime](runtime.md)）。

## 自托管群是什么

一个自托管群是一个标准的群，有自己的群 DID，由群主 Zone（用户拥有的一组设备）上的消息服务 msg-center 托管。群 DID 挂在群主 Zone 的名字下，和 Zone 的 DID 用同一种方法，例如 Zone 是 `did:web:test.buckyos.io` 时，群 DID 是 `did:web:<群标识>.test.buckyos.io`。

几个基本事实决定了扩展怎么设计：

- 群主 Zone 是唯一的权威。成员名单、对话、消息顺序、权限判断都在群主 Zone 的 msg-center 里完成。其他 Zone 的成员也能加入和收发消息，但规则只在群主这边执行。
- 信任上“全听群主的”。消息没有端到端加密，群主能读群里的所有对话。扩展不改变这一点：它是群主为自己的群加的业务逻辑。
- MessageHub（Desktop 里的消息应用，私聊、群聊和通知）是默认客户端。扩展声明的面板、公告等由 MessageHub 展示。
- 群的数据（配置、成员、消息）由 msg-center 保存。应用自己的业务数据（工单、账号对应关系、Hook 用到的数据）由应用自己保存和备份。

群里的对话分成多个群会话（Session，接口里的 `session_id`）。为了和 Agent Session、登录会话区分，本文一律写“群会话”：

- 默认群会话：群的主聊天，所有成员都在里面，`session_id` 为空。
- 具名群会话：群里另开的对话，例如一张工单、一节课。它有自己的成员范围和规则，可以由模板创建。
- 访客（guest）：只参与某个具名群会话、不是群成员的人，例如外部客户。

成员有三种角色：`owner`、`admin`、`member`。每种角色有一组能力，例如 `group.update_config`（改配置）、`session.create`（建群会话）、`session.post`（发言）。`owner` 拥有全部能力；`admin` 默认拥有除 `group.update_role`、`group.read_all`（读所有群会话）以外的全部能力；`member` 默认只有 `session.post` 和 `session.read`。

## 扩展能做什么

| 扩展方式 | 做什么 | 代码在哪里运行 |
| --- | --- | --- |
| 群配置 | 建群时一次写好模板、规则、公告、限额、面板和 Hook，之后按版本修改 | 应用调用 msg-center |
| 面板 | 在 MessageHub 的群会话详情里嵌入应用的一个页面 | 应用自己的子域名，在 iframe 里打开 |
| 业务 Hook | 有人入群、发言、读消息时，群主 Zone 回调应用的 HTTP 服务，由应用决定放行还是拒绝 | 应用的 HTTP 服务 |
| 自定义客户端 | 应用自己的页面直接读写群消息，也可以限定只能用它访问这个群 | 应用页面 |
| 代客户登录 | 应用为自己的外部客户签发登录凭据，让客户进入指定的群会话 | 应用后台调用 control-panel |

这些方式可以组合。典型的客服群是：配置建群和工单模板，面板显示工单摘要，Hook 做入群白名单和消息过滤，代客户登录给每个客户发一个专属链接。

扩展不能绕过群主 Zone 的规则：所有声明在写入时由 msg-center 校验，Hook 默认只能收紧权限（例外见“业务 Hook”一节）。

## 准备工作

应用要装在群主的 Zone 里。面板必须由群主 Zone 里的应用子域名提供；代客户登录要用应用自己的服务身份。一般的做法是写一个带后台的脚本应用，页面和后台都在它的子域名下。

所有群接口都是 msg-center 的 kRPC 方法，地址是 `/kapi/msg-center`。TypeScript SDK 没有为群接口单独封装函数，用通用的 kRPC 客户端调用，例如 `buckyos.getServiceRpcClient('msg-center').call('group.create', {...})`。调用者有两种：

- 应用页面在自己的子域名下，用当前用户的登录会话调用。群里的操作者就是这个用户。
- 应用后台用自己的服务身份调用（经本节点的 NodeGateway，见 [BuckyOS Runtime](runtime.md)）。群里的操作者是应用实例的所有者，客户端是这个应用。

两种情况下，群都知道请求来自哪个应用：会话令牌里的应用标识，就是“自定义客户端”一节里 `allowed_clients` 判断的对象。

操作者由会话令牌决定，参数里不能指定（传 `actor_did` 会被拒绝，原因是 `actor-is-derived-from-authentication`）。普通用户、管理员和应用都有建群的权限，谁调用 `group.create`，谁就是群主。

写操作可以带 `idempotency_key`：同一操作者用同一个键重试，得到第一次的结果；同一个键配不同的请求会被拒绝（`idempotency-key-reused`）。`group.create`、`group.apply_config` 必须带（缺了是 `idempotency-key-required`）。

## 群配置

### 建群

`group.create` 一次建好群、配置和初始的具名群会话：

```json
{
  "idempotency_key": "support-2026-001",
  "group_id": "support",
  "profile": { "name": "客服群" },
  "configuration": { "...": "见下文" },
  "sessions": [{ "session_id": "tickets", "template": "support", "title": "工单" }]
}
```

- `group_id` 可选，是群 DID 里的标识：1 到 63 个小写字母、数字或 `-`，不以 `-` 开头或结尾。不给就随机生成。也可以用 `group_did` 指定一个独立的 DID，这时这个 DID 的文档里 `controller` 必须是调用者、`host` 必须是本 Zone、`entity_type` 必须是 `group`。
- 建群前可以用 `group.check_id { "group_id": "support" }` 查这个标识在本 Zone 会得到的 `group_did`，以及 `available`（是否还没有被占用）。标识不合法时报 `invalid-group-id`。调用权限与 `group.create` 相同。被占用的标识建群时报 `group-did-already-used`。
- 入群方式是 `passphrase` 时必须带 `join_passphrase`，形如 `{ "passphrase": "...", "expires_at_ms": 1767225600000 }`。口令 1 到 128 个字符。不给 `expires_at_ms` 就长期有效；给了必须晚于当前时间，否则报 `passphrase-already-expired`。缺口令报 `passphrase-required`；入群方式不是 `passphrase` 时带了口令，报 `passphrase-requires-passphrase-policy`。群主 Zone 只保存口令的加盐摘要，口令明文不进配置、配置变更事件、公开的群文档和幂等记录。
- `sessions` 的每一项可以带 `session_id`、`template`、`membership`、`rule_overrides`、`title`（最多 64 个字符）。另有 `invitations` 可以同时邀请成员。
- 返回 `group_did`、配置版本 `revision`，以及新生成的 Hook 密钥 `hook_secrets`（见“业务 Hook”）。

一个可以照抄的完整配置在 `test/test_msg_center/group_ext_sample/common.ts` 的 `supportGroupConfig`。

### 配置的结构

| 键 | 含义 |
| --- | --- |
| `schema_version` | 固定为 `1` |
| `required_features` | 这份配置依赖的功能，可选值：`sessions`、`session_guests`、`message_relations`、`read_markers`、`hooks`、`allowed_clients`、`panels`。托管方不认识的值会让写入失败（`unsupported-required-feature:<值>`），避免配置在不支持的系统上被部分执行 |
| `profile` | 群资料，例如 `name` |
| `membership` | 入群方式 `join_policy`（`invite_only`、`request_and_approve`、`open`、`passphrase`，默认 `invite_only`，`passphrase` 见下文）；成员名单可见范围 `member_list_visibility`（`members`、`admins_only`、`public`，默认 `members`）；公开访客入口 `guest_entry` |
| `roles` | 每种角色的能力集合 |
| `default_session` | 默认群会话的规则 |
| `session_templates` | 具名群会话的模板：`{ "<模板名>": { "membership": ..., "rules": ... } }` |
| `limits` | 限额 |
| `display` | 群级的展示信息 |
| `access` | 允许哪些客户端访问（见“自定义客户端”） |
| `extensions.panels` | 面板声明（见“面板”） |

凭口令加入（`passphrase`）的群，申请人找到群后调用 `group.request_join { "group_did": "...", "passphrase": "..." }`。群主 Zone 核对口令和有效期后直接写入成员，不需要审批。空口令、错误口令、已过期的口令分别报 `passphrase-required`、`passphrase-mismatch`、`passphrase-expired`。口令过期只挡新加入，已有成员不受影响。从别的 Zone 加入时，口令由申请人的 Zone 转给群主 Zone 核对。申请人的 Zone 在收到答复前保存这个口令，用于断线后重试。只有建群时设过口令的群，才能用 `group.apply_config` 把入群方式改成 `passphrase`，否则报 `passphrase-required`。目前没有建群后更换口令的接口。

群会话的规则（`default_session` 和模板的 `rules`）：

| 键 | 含义 |
| --- | --- |
| `post`、`react` | 谁能发言、谁能回应：`"all_participants"`（默认）、`{"only": [...]}`（取 `owner`、`admin`、`member`、`guest` 的子集）、`"nobody"` |
| `history` | `from_join`（默认，只看加入后的）或 `all` |
| `history_before_join` | `from_join` 时，新参与者还能看到加入前的最近多少条，默认 32 |
| `allow_guests` | 是否允许访客，默认否 |
| `edit` | `edit_window_ms`、`recall_window_ms`：多久内可以编辑、撤回 |
| `receipts` | 已读回执：`hidden`（默认）、`count`、`readers` |
| `slow_mode_ms` | 慢速模式间隔 |
| `hooks` | 业务 Hook 绑定 |
| `panels` | 在这个群会话里额外显示的面板 id |
| `display` | 群会话级的展示信息，覆盖群级的同名项 |

模板的 `membership` 决定具名群会话的成员范围：`"inherit"`（全体群成员，默认）、`{"roles": ["owner", "admin"]}`（这些角色的成员）、`"explicit"`（逐个加入）。允许访客的只能是具名群会话，而且成员范围不能是 `inherit`，否则写入被拒绝（`guests-require-named-restricted-session`）。

规则怎么生效：

- `default_session` 只作用于默认群会话，以及群级的入群 Hook。
- 具名群会话用它的模板规则，再叠加这个群会话自己的覆盖项（建会话时或 `group.update_session` 的 `rule_overrides`）。没有模板的群会话用内置默认规则加覆盖项。

`display` 的内容：`announcement`（公告，最多 4096 字符）、`links`（最多 32 条，`https` 链接，标题最多 128 字符）、`files`（最多 32 个，`{ "title", "obj_id" }`）、`featured_members`（最多 32 个成员 DID）。

`limits` 的默认值同时也是上限：`max_members` 500、`max_sessions` 10000、`max_guests_per_session` 20、`max_message_bytes` 65536、`receipts_max_members` 100、`max_panels` 8；发言频率是每 `rate_window_ms` 毫秒内每人最多 `messages_per_window` 条，默认每 10000 毫秒 20 条（Agent 用 `agent_messages_per_window`，默认 10 条）。配置只能把它们收紧：数量只能调低，`rate_window_ms` 只能调大，违反时是 `invalid-group-limits`。

### 修改配置

`group.apply_config` 用 JSON Merge Patch 修改配置：

```json
{
  "group_did": "did:web:support.test.buckyos.io",
  "expected_revision": "<当前 revision>",
  "idempotency_key": "set-announcement-1",
  "patch": { "display": { "announcement": "春节期间暂停服务" } }
}
```

- 需要 `group.update_config` 能力，并且 `expected_revision` 必须是当前版本，否则拒绝（`revision-conflict:<当前版本>`）。这样两个管理者同时修改不会互相覆盖。
- 整份配置在合并后重新校验，已有群会话的规则也要重新通过校验；限额低于当前用量会被拒绝（`limits-below-current-usage`）。
- 返回新的 `revision`；如果这次写入了新的 Hook，还会返回 `hook_secrets`。

读取用 `group.get_config`（整份配置）和 `group.list_sessions`（每个群会话实际生效的 `panels`、`display`、`rules`）。两者都不返回 Hook 密钥。

## 面板

面板是 MessageHub 在群会话详情里显示的一个应用页面，例如工单摘要、课程进度。

### 声明

在 `extensions.panels` 里声明：

```json
{
  "extensions": {
    "panels": [
      { "id": "tickets", "title": "工单", "entry_url": "https://crm.test.buckyos.io/panel/", "scope": "group" },
      { "id": "sla", "title": "SLA", "entry_url": "https://crm.test.buckyos.io/panel/?view=sla", "scope": { "sessions": ["tickets"] } }
    ]
  }
}
```

- `id`：小写字母、数字和 `-`，1 到 63 个字符，群内唯一。
- `title`：1 到 64 个字符。
- `entry_url`：必须是 `https`，不能带用户名、密码和 `#` 片段；主机必须是群主 Zone 里某个应用的子域名，即 `<应用>.<Zone 域名>` 或 `<应用>-<Zone 域名>`。不满足时写入被拒绝（`invalid-panel-decl:untrusted-origin:<id>`）。
- `scope`：`"group"`（默认）表示所有群会话都显示；`{ "sessions": [...] }` 只在列出的群会话显示。群会话规则里的 `panels` 还可以按模板给群会话加面板。

### 页面拿到什么

MessageHub 用 iframe 打开面板，`sandbox` 是 `allow-scripts allow-same-origin allow-forms`，并在 URL 上附加查询参数：

| 参数 | 含义 |
| --- | --- |
| `group_did` | 群 DID |
| `session_id` | 具名群会话的 id；默认群会话时没有这个参数 |
| `session` | 群会话的规范地址 |
| `locale` | 当前界面语言 |

MessageHub 不把查看者的令牌、DID 或 Cookie 传给面板。面板页面用自己子域名下的登录会话调用 `/kapi/msg-center`，例如用 `group.list_messages` 统计工单，msg-center 按这个会话的身份判断它能读什么。

几点限制：

- `sandbox` 里没有 `allow-popups` 和 `allow-top-navigation`，面板不能打开新窗口，也不能让外层页面跳转。查看者还没登录过这个应用时，面板只能提示他先单独打开应用登录。
- 面板地址所在的服务入口不允许访客时，没有这个应用登录 Cookie 的请求会被网关重定向到 Zone 的登录页。
- 网关不会给应用的响应加 `X-Frame-Options` 或 CSP `frame-ancestors`。面板页面自己也不要加禁止被嵌入的头，否则 MessageHub 里显示不出来。

面板出错不会影响群会话本身：MessageHub 先探测地址是否可达，10 秒内没有加载完成就显示“面板不可用”和重试按钮；地址不是可信来源时只显示警告，不加载。在手机上，打开的面板占满整个页面。

## 业务 Hook

Hook 让应用参与权限判断：在某个时机，群主 Zone 把请求签名后发给应用的 HTTP 服务，应用回答放行还是拒绝。

### 绑定

写在群会话规则的 `hooks` 里：

```json
{ "point": "post", "service": "https://crm.test.buckyos.io/hook", "may_grant": true, "on_unavailable": "deny", "timeout_ms": 2000 }
```

| 键 | 含义 |
| --- | --- |
| `point` | 时机：`join`（入群或访客进入群会话）、`post`（发言）、`read`（读消息） |
| `service` | 回调地址，`http` 或 `https`，不能带用户名和密码 |
| `on_unavailable` | 服务不可用时怎么办：`deny`（拒绝）或 `native_only`（忽略这个 Hook，按群本身的规则判断） |
| `timeout_ms` | 超时，1 到 30000 毫秒 |
| `may_grant` | 只用于 `post`：为 `true` 时，Hook 放行可以让本来没有发言权的人发言 |
| `result_ttl_ms` | 只对 `read` 生效：放行结果缓存多久，避免每次读消息都回调 |

回调由 msg-center 发出，地址要从群主 Zone 上运行 msg-center 的节点访问得到，msg-center 不跟随重定向。Hook 服务放在应用的子域名下时，所在的服务入口要允许访客（`allow_guest: true`）：否则网关会把没有登录 Cookie 的回调重定向到登录页，Hook 就算不可用。请求的真伪由下面的签名保证。

什么时候调用：

- `join`：成员入群时（接受邀请、审批通过、开放加入），使用 `default_session` 的 Hook；访客进入具名群会话时（接受群会话邀请、通过公开访客入口提交请求），使用那个群会话的 Hook。
- `post`：每条发到群会话的消息。
- `read`：读取群会话的消息、变更、群会话列表，以及更新已读位置。

同一时机绑定多个 Hook 时按顺序调用：任何一个拒绝，操作被拒（`hook-denied`）；任何一个不可用且 `on_unavailable` 是 `deny`，操作被拒（`hook-unavailable`）。Hook 只在群本身的规则允许时才能放行；唯一的例外是 `post` 的 `may_grant`。对绑定了 `may_grant` 发言 Hook 的群会话，`group.check_access { group_did, session_id, action: "session.post" }` 返回 `"allowed": "hook_dependent"`，实际能否发言以提交结果为准。

几个行为要知道：

- 发言被 Hook 拒绝时，`msg.post_send` 正常返回 `ok: false`、`reason: "hook-denied"`；Hook 不可用时，调用本身报错 `hook-unavailable`，调用方可以重试。
- `group.list_sessions`、`group.changes` 会把读 Hook 拒绝或不可用的群会话内容过滤掉，调用成功但列表不完整；直接读那个群会话则返回错误。
- Hook 是在这次写操作的数据库事务里同步调用的，等待期间其他写操作要排队（默认的 SQLite 存储上是整个 msg-center 的写操作）。Hook 只做快速的资格判断，超时设短，不要在里面做长任务。

### 请求和签名

请求是 `POST`，`Content-Type: application/json`，正文是：

```json
{ "operation": "post", "actor": "<操作者 DID>", "group_did": "...", "group_host": "<群主 Zone 的 DID>", "session_id": "tickets", "msg": { "...": "发言时是消息对象，其他时机为 null" } }
```

默认群会话和群级入群时 `session_id` 为 `null`。应用回答 HTTP 2xx 和 `{"decision": "allow"}` 或 `{"decision": "deny"}`。非 2xx 状态、超时、正文无法解析或没有 `decision`，都算不可用。请求里没有 msg-center 的服务令牌。

每个请求带两个头：

- `X-BuckyOS-Hook-Timestamp`：Unix 时间，单位秒；
- `X-BuckyOS-Hook-Signature`：小写十六进制的 HMAC-SHA256，密钥是这个绑定的密钥（按 UTF-8 字节），消息是 `"<timestamp>." + 原始正文`。

应用要先验签再处理：时间和本机相差超过 300 秒的拒绝，签名不符的拒绝。Deno 的验签代码见 `test/test_msg_center/group_ext_sample/common.ts` 的 `verifyHookRequest`，它不依赖 BuckyOS 的任何运行时；Rust 可以用 `buckyos_api::verify_group_hook_signature`。

### 密钥

密钥由群主 Zone 在写入绑定时生成（43 个字符的 base64url 字符串），只在那次写入的返回里出现一次：`group.create`、`group.apply_config`、`group.create_session`、`group.update_session` 的结果里有 `hook_secrets`，每项是 `{ "scope", "index", "secret" }`。`scope` 是 `default_session`、`template:<模板名>` 或 `session:<群会话 id>`，`index` 是绑定在 `hooks` 数组里的位置。之后任何接口都读不到它，应用要自己保存（不要写进日志或提交到代码库）。

换密钥用 `group.rotate_hook_secret { group_did, session_id, index }`，返回新的 `revision` 和 `secret`。不给 `session_id` 表示默认群会话的 Hook；群会话没有自己覆盖 `hooks` 时，换的是它模板上的密钥，用这个模板的所有群会话一起换。换了之后旧密钥签名的请求就验不过，服务按“不可用”处理，所以要尽快把新密钥交给 Hook 服务。

## 自定义客户端

应用可以不依赖 MessageHub，用自己的页面做一个完整的群客户端。用到的接口：

| 接口 | 用途 |
| --- | --- |
| `group.list_by_member` | 当前用户所在的群、收到的群邀请和群会话邀请 |
| `group.check_access { group_did, action: "group.invite_member" }` | 查询当前用户在群里能否直接邀请成员 |
| `group.invite_member { group_did, member_did, idempotency_key }` | 邀请指定成员，返回邀请 ID、成员 DID、过期时间和成员状态 |
| `group.list_sessions` | 群里的群会话和各自生效的面板、展示信息、规则 |
| `group.list_messages { group_did, session_id, after_seq, limit }` | 按序号分页列出消息（序号和对象 id）；加 `with_object: true` 时一并返回消息对象 |
| `group.changes` | 增量变化 |
| `group.update_read_marker { group_did, session_id, last_read_seq }` | 更新已读位置 |
| `msg.post_send` | 发消息：消息对象的 `kind` 为 `group_msg`，`to` 列表里是群 DID，`to_session` 是群会话 id |

MessageHub 的访客页面就是用这些接口写的，代码在 `src/frame/desktop/src/app/messagehub/guest/` 和 `src/frame/desktop/src/app/messagehub/datamodel/sessionApi.ts`，可以参照。

直接邀请成员时，先查 `group.check_access`，仅在 `allowed` 为 `true` 时打开选人器。默认群主和管理员有邀请权限，群配置可以调整角色的权限。已加入其他 Zone 托管的群时，成员在自己的 Zone 调用这两个接口即可。群主 Zone 在提交邀请时会再次核对权限。网络错误时可以用同一个 `idempotency_key` 重试同一次邀请。

如果希望这个群只能通过你的应用访问，设置 `access`：

```json
{ "access": { "allowed_clients": { "only": ["<你的 AppId>"] }, "allow_unverified_remote": false } }
```

- `allowed_clients` 默认是 `"any"`。设成 `{"only": [...]}` 后，只接受会话令牌里的应用标识在列表里的调用，其他的被拒绝（`client-not-allowed`）。应用页面的登录会话和应用后台的服务身份，应用标识都是这个应用的 AppId，例如 `buckyos-systest.buckyos.bns.did`；Desktop 里的 MessageHub 用的是 `control-panel`。
- 这个限制对群主也一样，包括改配置和删群。不把 `control-panel` 列进去，群主在 Desktop 里也不能再打开、修改或删除这个群，只能通过列出的应用操作。
- 其他 Zone 的成员通过跨 Zone 调用访问时，群主 Zone 无法确认他们用的是什么客户端。`allow_unverified_remote` 为 `true` 时允许这类调用，为 `false`（默认）时拒绝。

## 外部客户：访客和代客户登录

### 访客进入群会话

外部客户以访客身份参与一个具名群会话，不进群成员名单。有两种方式：

- 群成员邀请：`group.invite_session_guest { group_did, session_id, member_did }`，对方用 `group.accept_session_invitation` 接受。
- 公开访客入口：配置 `membership.guest_entry`，例如 `{ "session_template": "support", "max_open_per_guest": 3, "auth_methods": { "password": true } }`。访客通过 `group.submit_guest_request`（带一个 `request_id`，重复提交得到同一个群会话）申请，系统按模板为他新建一个群会话；每人同时最多开 `max_open_per_guest` 个（1 到 20）。入口用的模板必须允许访客，成员范围不能是 `inherit`。`auth_methods` 决定访客能用哪些方式登录（`oauth`、`password`、`self_register`、`did_login`），默认都不开，不接受匿名访客。

MessageHub 提供访客页面 `/messagehub/guest?group=<群 DID>&session=<群会话 id>`，访客登录后在这里参与群会话。

### 代客户登录

如果客户已经是你应用的用户（有你自己的账号体系），可以让应用直接为他签发登录凭据，不用他再注册：

1. 应用实例的所有者在 Desktop 的应用详情页打开“本应用为外部客户代登录”开关（接口是 control-panel 的 `apps.app_login.set { app_instance_id, enabled }`，只有所有者能改）。默认关闭；关闭时签发会被拒绝，原因是 `zone_method_disabled`，细节 `app_login_disabled`。关掉开关会结束这个应用签入的所有登录会话。
2. 应用后台用自己的服务身份调用 control-panel 的 `user.app_login.issue`：

   | 参数 | 含义 |
   | --- | --- |
   | `kind` | `code`（默认，一次性登录码，10 分钟有效）或 `link`（48 小时有效的客户链接，必须带 `resource`） |
   | `external_account_id` | 客户在你的系统里的标识，1 到 256 个字符；系统只保存它的摘要。同一个标识总是对应同一个 Limited 账号，第一次签发时创建 |
   | `show_name` | 新建账号时的显示名 |
   | `resource` | 要邀请他进入的群会话：`{ "kind": "group_session", "group_did", "session_id", "title" }`，以应用所有者的名义邀请 |
   | `return_path` | 登录后去哪里，必须是以 `/` 开头的路径 |

   Limited 是权限最小的账号类型，它的登录会话是受限会话，只能调用显式开放的方法，见[权限与隐私](../../doc/zh_CN/permission-and-privacy.md#受限会话)。每个应用实例每分钟最多签发 60 次。
3. 把凭据交给客户：
   - 登录码：在应用自己的页面上调用 `auth.app_login.exchange { code, nonce, return_path }`（不需要登录，每个来源地址每分钟最多 30 次），得到 `callback_url` 后跳转过去，完成登录并回到应用子域名下的 `return_path`。用同一个 `nonce` 重试得到同样的结果，换一个 `nonce` 再兑换已用过的码会被拒绝。
   - 客户链接：形如 `https://<Zone 域名>/sso/invite/<id>#s=<密钥>`，在 Zone 根域名上打开，`return_path` 是 Zone 根域名下的路径（例如访客页面）。客户可以一直用链接进入，直到过期；客户设置了密码之后，再打开链接会要求输入密码。

TypeScript SDK 提供了对应的函数：后台用 `issueAppLoginCode`、`issueAppCustomerLink`，页面用 `loginByAppAccessToken` 或 `completeAppAccessTokenLogin`（兑换并跳转）。

## 示例

- `src/apps/sys_test/`（系统自带的 `buckyos-systest` 应用）的客服群用例：页面上的 `support_group` 卡片建群（`support` 模板、具名群会话、群公告，并把应用的 `GET /support/panel` 声明为面板），后台用应用的服务身份生成 48 小时客户链接。源码在 `support_group.ts`（后台）和 `web/src/support_group.ts`（页面）。
- `test/test_msg_center/group_ext_sample/`：每种扩展一个最小文件。`setup_group.ts` 建群并保存 Hook 密钥，`hook_server.ts` 是验签和放行规则，`panel/index.html` 是面板页，`app_backend.ts` 演示代客户登录的登录码流程。

## 调试

- 看配置是否写对：`group.get_config`、`group.list_sessions`。写入失败时错误原因会指出哪一项，例如 `invalid-panel-decl:untrusted-origin:<id>`、`invalid-hook-binding`、`invalid-group-limits`、`unsupported-required-feature:<值>`、`guests-require-named-restricted-session`。
- 看某个人能不能做某件事：`group.check_access { group_did, session_id, action }`，`action` 是 `session.read`、`session.post` 或某个能力名，返回 `allowed` 和 `reason`。
- Hook 被拒时看原因：`hook-denied` 是服务回答了拒绝；`hook-unavailable` 是服务不可用（地址访问不到、超时、被重定向、验签失败后服务返回了非 2xx）。先确认 msg-center 所在的节点能访问到 `service` 地址，再确认服务用的是最新的密钥。
- 面板显示“面板不可用”：确认应用在运行、`entry_url` 在浏览器里能直接打开；页面需要登录时，先单独打开应用登录。
- 测试完删除群：`group.delete { group_did }`，只有群主能删。
- `buckyos` CLI 没有群相关的命令，调试时用 kRPC 客户端直接调用 msg-center，写法参照 `test/test_msg_center/group_ext_sample/common.ts`。

## 对应实现

- `src/frame/msg_center/src/group_types.rs`：群配置、群会话规则、限额、面板声明、Hook 绑定和它们的校验，客户端限制
- `src/frame/msg_center/src/group_service.rs`：`group.*` 方法：建群、改配置、换 Hook 密钥、Hook 调用、访问检查、访客入口、操作者与客户端的确定
- `src/frame/msg_center/src/owner_session.rs`：从会话令牌取出调用者和应用标识
- `src/frame/msg_center/src/msg_center.rs`：`msg.post_send` 对群消息的处理（`to_session`）
- `src/frame/msg_center/src/group_http.rs`、`group_remote.rs`、`group_sync.rs`：跨 Zone 访问与同步
- `src/kernel/buckyos-api/src/group_hook.rs`：Hook 签名、验签与密钥生成
- `src/kernel/buckyos-api/src/app_availability.rs`：会话令牌里的应用标识（`appid`）
- `src/kernel/buckyos-api/src/rbac_config.rs`：建群权限（`obj://msg-center/group`）
- `src/rootfs/etc/boot_gateway.yaml`：网关对应用子域名的登录检查与重定向（影响面板和 Hook 地址）
- `src/frame/control_panel/src/app_login.rs`：代客户登录（`user.app_login.issue`、`auth.app_login.exchange`、`apps.app_login.*`）
- `src/frame/control_panel/src/exclusive_invite.rs`：客户链接和 `return_path` 校验
- `src/kernel/buckyos-api/src/hybrid_sso.rs`：登录码、客户链接的有效期与签发频率
- `src/frame/desktop/src/app/messagehub/extensions/`：MessageHub 的面板宿主（iframe、查询参数、可信来源、加载超时）与扩展信息展示
- `src/frame/desktop/src/app/messagehub/guest/`：访客页面
- `src/frame/desktop/src/app/messagehub/datamodel/sessionApi.ts`：MessageHub 调用群接口的封装
- `src/frame/desktop/src/app/app-service/pages/DetailPage.tsx`：“本应用为外部客户代登录”开关
- `../buckyos-websdk/src/app_login.ts`：SDK 的代客户登录函数
- `src/apps/sys_test/support_group.ts`、`src/apps/sys_test/web/src/support_group.ts`：客服群示例
- `test/test_msg_center/group_ext_sample/`：最小样例

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [Self-Host Group v2](../../design/message_hub/Self-Host-Groupv2.md)
- [BuckyOS Self-host Group 的应用扩展架构设计](<../../design/message_hub/BuckyOS Self-host Group的应用扩展架构设计.md>)
- [扩展 self-host group](../../design/sdk/扩展self-host-group.md)
- [Session Only Member 设计](<../../design/message_hub/Session Only Member 设计.md>)
