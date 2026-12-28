# 跨 Zone 头像与显示名 TODO

2026-12-14 立项，未实施。修复方向按 12-14 owner 认可的建议：资料由用户自己的 Zone 发布，看的一方由自己的 Zone 代取。

来源：用户反馈 MessageHub 群里其他 Zone 成员的头像不显示；owner 12-14 追问 AIWS 协作者头像。#810 只修了 400（`/1.0/identifiers` 路径里的冒号），没有修头像本身。证据是真实 Zone DV [`cross-zone-avatar.spec.ts`](../src/frame/desktop/tests/dv/cross-zone-avatar.spec.ts)（未提交）。

源码基线：buckyos `000cb6fa1`、buckyos-base `dbff619`。

涉及仓库：

| 仓库 | 改什么 |
| --- | --- |
| buckyos | system-config 的 Zone resolver（发布本 Zone 用户的公开资料；替 Zone 内代取其他 Zone 用户的资料）、msg-center、Desktop 的 DID 展示、AIWS、`doc/zh_CN` |
| buckyos-base | 不改。name-client 的 `resolve_user_profile` 已有，直接用；Q5 选“改合并规则”时才动 |

## 0. 要解决的事

用户在 Desktop 设置的头像和显示名，其他 Zone 的人在 MessageHub（群、好友请求、联系人）和 AIWS（协作者头像栏、人员字段）里都看不到，只显示首字母。

12-14 在 PVE 三 Zone（VM 300–303，部署的是 12-10 的构建）上跑 DV。charlie 看 bob，两人都设了 192 px 的 JPEG 头像：

| 检查 | 结果 |
| --- | --- |
| bob 自己的 Zone：`/1.0/identifiers/did:bns:bob` | 200，返回的是 ZoneDocument，没有头像 |
| charlie 的 Zone：`/1.0/identifiers/did:bns:bob` | 503 `zone resolver has no answer for did:bns:bob#zone` |
| 群（两人不是好友）：消息发送者、成员列表 | 首字母（charlie 自己的头像正常） |
| 好友请求的 `peer_avatar` | 空 |
| 接受后双方联系人的头像 | 空 |
| bob 换头像后 90 秒 | 没有传到 charlie |
| AIWS 头像栏（双向） | 首字母；对照项（自己的头像）正常 |
| AIWS 人员字段 | 未验：部署的构建还没有这个控件；HEAD 里它只查本 Zone 的 `user.list` |

## 1. 现状（按基线核对）

- **头像只存在本 Zone。** 头像写在 system-config 的 `users/<id>/profile`。control-panel 的 [`user.profile.set`](../src/frame/control_panel/src/user_mgr.rs#L1520) 只接受 `scope=local`（[L1529-L1534](../src/frame/control_panel/src/user_mgr.rs#L1529-L1534)），校验头像（≤192 px，data URL ≤512 KB，[image_data_url.rs:4-5](../src/frame/control_panel/src/image_data_url.rs#L4-L5)）后只写本地。
  - BNS 上的 owner 文档由所有者私钥签名。它有 `avatar` 字段，但激活用的 `OwnerDocument::new` 写的是 `None`（[user.rs:165](../../buckyos-base/src/name-lib/src/user.rs#L165)）。
  - 私钥不在 Zone 里，Zone 不能重签 owner 文档。
- **设计好的位置没人提供，也没人读。**
  - name-lib 有 `DidDocType::User` 和 `UserProfile`（[user_profile.rs:381](../../buckyos-base/src/name-lib/src/user_profile.rs#L381)）。
  - `UserPrivateProfile::to_public_profile()`（[L524](../../buckyos-base/src/name-lib/src/user_profile.rs#L524)）按字段隐私设置投影，默认公开。
  - name-client 有 [`resolve_user_profile`](../../buckyos-base/src/name-client/src/profile_resolver.rs#L52)：先取 owner 文档，再取 `?type=user` 的资料，然后合并。
  - 但 Zone resolver 把 `type=user` 当成 `type=owner` 回答，回的是 owner 文档：见 [zone_did_resolver.rs:124-127](../src/kernel/sys_config_service/src/zone_did_resolver.rs#L124-L127)、[L1008](../src/kernel/sys_config_service/src/zone_did_resolver.rs#L1008)、[L1138](../src/kernel/sys_config_service/src/zone_did_resolver.rs#L1138)。
  - buckyos、websdk、BuckyOSApp 里都没有代码调用 `resolve_user_profile` 或请求 `type=user`。
- **看的一方的 Zone 对外部 DID 没有回答。**
  - 外部 DID 走 [`resolve_foreign`](../src/kernel/sys_config_service/src/zone_did_resolver.rs#L1122)。store 里没有时回答 NoOpinion，即 HTTP 503（[L1172](../src/kernel/sys_config_service/src/zone_did_resolver.rs#L1172)），意思是让客户端退回自己的解析链。
  - Zone 内的服务（name-client）退回后能从 BNS 取到 owner 文档，但里面没有头像。
  - name-client 的 web 渠道（`https://{name}.{bns_root}/.well-known/{type}.json`，[web_provider.rs](../../buckyos-base/src/name-client/src/web_provider.rs)）对 did:bns 是 normal 级来源。normal 来源只接受 owner 签名的 JWT（[verify.rs:287-293](../../buckyos-base/src/name-client/src/resolver/verify.rs#L287-L293)），所以即使家 Zone 提供不签名的资料，这条路也通不过。
  - 浏览器里的 Desktop 没有自己的解析链，503 就是失败。
- **Desktop 请求的文档类型不对。** [`fetchDidDocument`](../src/frame/desktop/src/presentation/store.ts#L118) 不带 `type`，Zone 用默认类型 `zone`（`DEFAULT_DID_DOC_TYPE`）。`did:bns:bob` 既是 Zone 又是 owner，bob 自己的 Zone 因此回 ZoneDocument，[`presentDidDocument`](../src/frame/desktop/src/shared/presentation/model.ts#L287) 就把人当成 Zone 展示。MessageHub 的 [`HubAvatar`](../src/frame/desktop/src/app/messagehub/HubAvatar.tsx#L141) 走的就是这条路。
- **msg-center**
  - 目录服务按 owner 文档顶层的 `display_name`/`avatar` 描述联系人（[network_directory.rs:138-140](../src/frame/msg_center/src/network_directory.rs#L138-L140)、[L207](../src/frame/msg_center/src/network_directory.rs#L207)），缓存 600 秒。
  - 好友请求带的资料提示有长度上限 `MAX_PROFILE_HINT_AVATAR_CHARS = 2048`（[friend_service.rs:33](../src/frame/msg_center/src/friend_service.rs#L33)、[L359](../src/frame/msg_center/src/friend_service.rs#L359)）。DV 用的 192 px JPEG 约 18.7k 字符，提示里的头像被丢掉。
  - 收到提示时只在联系人没有头像时写入（[L1159](../src/frame/msg_center/src/friend_service.rs#L1159)），之后的修改不会更新。
  - 没有界面能手工设置联系人头像（`contact.update_contact` 能改 `avatar`，但没有调用方）。
- **AIWS**
  - 头像栏的 [`Face`](../src/frame/desktop/src/app/aiworkspace/ui/framework/members.tsx#L52) 只画首字母。
  - [`useDirectory().avatar`](../src/frame/desktop/src/app/aiworkspace/ui/permissions/aclData.ts#L143) 只来自本 Zone 的 `user.list`。外部用户的 `PresenceMember.principal` 是 DID，永远查不到。
  - 以访客身份进入别人工作区的人，未必有权列对方 Zone 的用户。
  - [`FaceImage`](../src/frame/desktop/src/app/aiworkspace/ui/people.tsx#L43)（人员字段）用的是同一个目录。
- **设计原意。** [BNS 设计](../design/arch/BNS%20去中心的名字系统.md) 的“通过 did:bns:bob 添加好友后，得到其头像信息”一节（L792-L805）写道：
  - 不上链的资料由所属 Zone 在 `.well-known` 下提供。
  - 走 HTTPS 时可以不签名；走 HTTP 时必须是用 key@zone 签名的 JWT。
  - owner 文档里已经配置的属性不能被覆盖（见 Q5）。

## 2. 方案

本地用户和其他 Zone 的用户走同一条路：

1. **家 Zone 发布公开资料。** 本 Zone 用户的 `did?type=user` 回答 `users/<id>/profile` 的公开投影。`/.well-known/user.json` 走同一个 `resolve`，不用另做。
2. **看的一方的 Zone 代取。** Zone resolver 遇到外部 DID 的 `type=user`，不再回答 NoOpinion，而是去对方的家 Zone 取，缓存后回答。
   - Zone resolver 是 Zone 内服务的 zone locker（Authority 级，[source.rs:81-88](../../buckyos-base/src/name-client/src/resolver/source.rs#L81-L88)），不签名的回答也会被接受。
   - 这样 Zone 内所有用 name-client 的服务和浏览器里的 Desktop 都能拿到。
3. **使用方按人请求 `type=user`。** Desktop 展示人、msg-center 描述联系人、AIWS 都走它。

不变的部分：

- owner、zone、device 文档的回答不变，签名保留，密钥材料完全不经过这条路。
- 资料只用来展示，不参与任何校验。
- 真实性来自对家 Zone 主机的 HTTPS，与 BNS 设计里“走 HTTPS 可以不签名”一致。
- 不新增落盘格式：缓存只在内存，联系人表已有 `avatar` 列。

## 3. 任务

### P. 家 Zone 发布公开资料（system-config）

- **P1** 查询类型是 `DidDocType::User`、对象是本 Zone 用户时，回答 `UserPrivateProfile::to_public_profile()`。
  - 本 Zone 用户包括 zone owner，按 [`resolve_zone_owner`](../src/kernel/sys_config_service/src/zone_did_resolver.rs#L1183) 处理。
  - 也包括其他成员：短名走 [`resolve_in_zone_owner`](../src/kernel/sys_config_service/src/zone_did_resolver.rs#L1031)，按全局 DID 查询的成员走 `resolve_foreign` 的 store 分支（例如 owner 文档的 `binded_zone_list` 指向本 Zone 的 `did:bns:x`）。
  - 回答的 `did` 填查询的 DID，未签名 JSON，带 `docHash`。
  - `users/<id>/profile` 不存在时，照旧回答 owner 文档（`UserProfile` 能解码 owner 文档）。
  - `type=owner` 的回答不变。
- **P2** 在 `zone_did_resolver_tests.rs` 补测试：
  - `type=user` 回公开资料；
  - 设为不公开的头像不出现；
  - `type=owner` 仍是原来的签名文档；
  - 没有资料时退回 owner 文档；
  - `/.well-known/user.json` 返回裸文档。

### V. 看的一方的 Zone 代取（system-config）

- **V1** `resolve_foreign` 遇到 `DidDocType::User`，cache 和 store 都没有回答时：
  - 用 buckyos-api 的 [`canonical_zone_of`](../src/kernel/buckyos-api/src/cross_zone_auth.rs#L248) + [`zone_hostname`](../src/kernel/buckyos-api/src/cross_zone_auth.rs#L326) 找到家 Zone 的主机名，做法同 HomeStation、verify-hub。
  - 解析用 system-config 自己的 name-client，但跳过 zone locker（就是它自己），可以用已有的 `RESOLVE_NO_ZONE_LOCK_HEADER` 或不配 zone locker。这样密钥只来自 BNS。
  - `GET https://<host>/1.0/identifiers/<did>?type=user`，超时 5 秒左右。
  - 只接受 200、`documentStatus=active`、文档 id 等于查询 DID 的回答。
  - 按 `UserProfile` 解析后只保留已知字段（丢掉 `extra`），作为 Active JSON 回答。
- **V2** 缓存放内存：成功 10 分钟；失败时旧值最多再用 24 小时；对方明确回答没有资料的，10 分钟。同一个 DID 同时只发一次请求，锁不跨网络请求。
- **V3** 取不到（无主机、超时、对方 5xx、id 不符）时回答 NoOpinion，和现在一样。绝不回 404 或 500，见文件头的状态码纪律。
- **V4** 补测试：用假家 Zone 覆盖成功、id 不符、超时退回 503、过期后用旧值。
- system-config 目前没有直接发 HTTPS 的代码，见 Q3。

### M. msg-center

- **M1** [`network_directory`](../src/frame/msg_center/src/network_directory.rs#L207) 描述人时，先取 `type=user` 的资料，再取 owner 文档：
  - `display_name`、`avatar` 先看资料，再看 owner 文档，与 Desktop `presentUser` 的顺序一致，见 Q5。
  - zone 绑定等仍以 owner 文档为准。
  - 也可以直接用 `resolve_user_profile`，但它的合并规则是 owner 文档优先（[profile_resolver.rs:203](../../buckyos-base/src/name-client/src/profile_resolver.rs#L203)）。
- **M2** `MAX_PROFILE_HINT_AVATAR_CHARS` 改成和头像上限一致（512 KB data URL，约 700k 字符），见 Q8。
- **M3** 其他 Zone 联系人的名字和头像跟随对方发布的资料：
  - 收到好友请求、接受请求、`describe` 拿到新值时，与联系人记录不同就更新。
  - 去掉 [L1159](../src/frame/msg_center/src/friend_service.rs#L1159) 的 `is_none` 条件；名字只在没被本人改过时跟随（判断方式与现在一致：为空或等于 DID）。
  - 联系人表结构不变，不升版本。实施时再核对一次 `readers.toml`。见 Q7。

### D. Desktop

- **D1** [`didPresentationLoader`](../src/frame/desktop/src/presentation/store.ts#L131) 的 `kind` 为 `user` 时：
  - 先请求 `?type=user`，失败再请求 `?type=owner`，不再用默认类型。
  - App 桥接的 `buckyos.resolve_did(did, docType)` 已支持类型参数，同样传入。
  - `presentUser` 时，资料作为 `profile`，owner 文档作为 `document`。
  - 这也修好了本 Zone 用户被展示成 Zone 的问题。
- **D2** 核对 MessageHub 的联系人列表、好友请求、群成员在联系人记录有头像和没头像时用哪一个，M3 之后两边应一致。

### A. AIWS

- **A1** `useDirectory()` 对 `user.list` 里没有的 DID principal，名字和头像退到 DID 展示（`useDidPresentation(did, 'user')`）。
- **A2** 头像栏的 `Face` 改成和 `FaceImage` 一样：有图显示图，没图显示首字母。
- **A3** 确认 `/1.0/identifiers` 在 AIWS 的主机名下也路由到 system-config（[boot_gateway.yaml](../src/rootfs/etc/boot_gateway.yaml) 优先级 130 按路径匹配），访客会话不登录也能读。在 DV 里验证。

### F. 文档

- `doc/zh_CN/permission-and-privacy.md` L328 起列出数据离开 Zone 的途径，加一条“公开资料：隐私设置为公开的显示名、头像等，任何人按 DID 可以读到”。L337 关于跨 Zone 登录的说法同步核对。
- `doc/zh_CN/kernel-system-config.md`：
  - `users/<user>/profile`（L67）补一句“公开投影由 Zone resolver 以 `type=user` 发布”；
  - resolver 一节写明外部 DID 的 `type=user` 由本 Zone 向对方的家 Zone 代取。
- 检查 `doc/zh_CN/protocol-open-internet.md` 里 DID 文档类型的列表是否要补 `user`。
- `design/arch/BNS 去中心的名字系统.md` 写的是 `.well-known/doc.json`，实际是 `.well-known/{doc_type}.json`。顺手更正，或者留给 owner。

## 4. 验收

- `cargo test -p system_config`（P2、V4）；`cargo test -p msg_center`（M1–M3 的单测）。
- Desktop：`pnpm check`；为 `didPresentationLoader` 的类型顺序补单测；AIWS 相关 e2e 照跑。
- 真实 Zone DV：把 HEAD 部署到 PVE 的 VM 300–303，跑 `cross-zone-avatar.spec.ts`。
  - 回滚快照 `pre_avatar_20261214`。
  - spec 改为请求 `?type=user`，并加一条“设为不公开后读不到头像”。
  - 期望：
    - 两个 Zone 的 `type=user` 都带 bob 的头像；
    - 群消息发送者、成员列表、好友请求、双方联系人都显示头像；
    - bob 换头像后，在缓存时间内（resolver 10 分钟 + msg-center 目录 10 分钟）传到 charlie；
    - AIWS 头像栏双向显示头像；
    - 人员字段的头像在 HEAD 里验证。
  - 等待时间按 Q4 定的时效写进 spec。

## 5. 待 owner 裁决

| # | 问题 | 建议 | owner 答复 |
| --- | --- | --- | --- |
| Q1 | 公开资料谁能读 | 任何人按 DID 都能读（不登录），范围由隐私设置决定，在隐私文档里写明。另一种是要求跨 Zone 登录后才给（`CrossZoneClient`），要多一次登录，代取也更复杂 | |
| Q2 | 谁去家 Zone 取 | 看的一方 Zone 的 system-config（V）：Desktop、msg-center、HomeStation 都受益。另两种都更差：各服务用 name-client 自己取，要放宽“normal 来源必须签名”的通用规则（动 buckyos-base 的校验）；浏览器直接取会遇到跨域，访客也拿不到 | |
| Q3 | system-config 要发 HTTPS 请求 | 用 workspace 已有的 `reqwest`（buckyos-api 已依赖它），system-config 直接加依赖。按 AGENTS.md，引入依赖要确认 | |
| Q4 | 换头像后多久让别人看到 | 最长约 20 分钟（resolver 10 分钟 + msg-center 目录 10 分钟），不做推送（机制越少越好）。要更快就把两处缓存都缩短 | |
| Q5 | 显示名以谁为准 | 资料优先，owner 文档兜底（Desktop `presentUser` 现在就是这个顺序）。owner 文档的 `display_name` 是激活时写的，Zone 不能重签，若 owner 文档优先，改显示名永远传不出去。这与 BNS 设计“owner 文档里配置的属性不能被覆盖”、name-client `resolve_user_profile` 的合并规则相反；选资料优先时，msg-center 不用 `resolve_user_profile` 的合并结果（M1），buckyos-base 不改 | |
| Q6 | 其他 Zone 的 Agent 头像 | 不在本期。Agent 文档自带 `avatar`，走的是另一条路，单独查 | |
| Q7 | 其他 Zone 的联系人跟随对方发布的资料 | 跟随（M3）。现在没有界面手工设置联系人头像；以后加备注名时，备注名单独存，不覆盖 | |
| Q8 | 好友请求里的资料提示 | 保留并把上限提到头像上限（M2），对方 Zone 暂时取不到时也有头像。另一种是有了 V 之后不再带头像 | |
| Q9 | 头像放在资料里（data URL）还是给 URL | 先沿用现在的 data URL（≤512 KB），一次回答带全。等头像改存 NamedStore（BNS 设计里的 `cyfs://` 链接）时再换成链接 | |

## 6. 顺带发现，不在本 TODO

- DV spec 还没提交。12-10 的部署构建没有 AIWS 的多人人员字段（`multiple`），所以那一项没验。
- 12-10 的构建里，从工作区页面用 DID 登录会报 `resource_grant_missing`（12-11 才有这个功能）。DV 改用定向邀请（`ws.issue_share`）绕开了。

## 7. 实施记录（12-14）

Q1–Q9 的 owner 答复栏是空的，全部按“建议”一栏实施。代码未提交。

改动：

- P：`zone_did_resolver.rs` 对 Zone 内用户（包括 Zone owner）的 `type=user`，回答 `users/<user>/profile` 的公开投影（`to_public_profile`），文档 `did` 为所查 DID。回答时写上当前时刻作为 `iat`：name-client 收 zone locker 的回答时要算出 revision，文档没有 `iat`/`exp` 就整条丢弃，msg-center 便拿不到资料。
- V：新增 `foreign_profile.rs`。Zone 外 DID 的 `type=user`，按对方 DID 绑定的 Zone 请求 `https://<主机>/1.0/identifiers/<did>?type=user`，带 `BuckyOS-Resolve-Proxied: 1`，带这个头的请求不再转取。
  - 只收 `200`、`active`、`did` 一致的回答，按 `UserProfile` 解码并去掉附加字段。
  - 缓存 10 分钟（明确没有资料的也缓存）；失败后 60 秒内不重试，旧值最多再用 24 小时；同一 DID 同时只取一次。
  - system-config 新增依赖 `name-client`、`reqwest`（Q3，都是 workspace 已有的依赖），启动时初始化 name-client（不开 zone locker）。
- M1：`network_directory` 描述用户时再取 `type=user`，有资料就以它的名字和头像为准。
- M2：资料提示的头像上限是 32 KiB，不是 TODO 写的约 700k 字符。跨 Zone 收消息的对象上限是 64 KiB，消息以 JWT 传输还会膨胀约 4/3，700k 的头像会让整条请求被拒。超过 32 KiB 的头像不随请求走，由下面的后台跟随从对方资料补上。
- M3：
  - 收到请求、收到接受时，把提示里的头像写进联系人；名字只在为空或等于 DID 时跟随（`follow_profile`）。
  - 发送方的资料提示原来取自己通讯录里自己的记录，但通讯录投影不含自己，提示一直为空。现在改取 Zone 共享通讯录里自己的记录。接受消息原来不带提示，现在也带。
  - 提示里没有头像时，投递提交后在后台 `describe` 一次补上；有头像时不再查。提示来自对方 Zone，比本地缓存新，查缓存反而可能把新头像换回旧的。
  - `contact.list_contacts` 时，对其他 Zone 的联系人（不论是否好友）后台 `describe` 一次，与记录不同就更新。
  - 后台任务都在投递提交之后启动。放在提交前，会与 `commit_dispatch_records` 的先读后写事务冲突，SQLite 立即报 locked，投递返回 503。单测里约一半概率失败。
  - 联系人表结构没变。
- D1：`didPresentationLoader` 的 `kind=user` 依次请求 `type=user`、`type=owner`、默认类型，App 桥接同样传类型。
- D2：`HubAvatar` 在联系人没有头像时，对 `did:bns:`/`did:web:` 用 D1 的展示。
- A1/A2：
  - `aclData` 对外部 DID 和本 Zone 账号名都按 D1 取展示。工作区里本地用户的主体是短名，比如 `charlie`，由工作区所在 Zone 的解析器回答。
  - `members.tsx` 的 `Face` 改用 `ObjectImage` 显示头像。
- A3：工作区域名下的 `/1.0/identifiers/` 不登录可以访问，已核对，无改动。
- F：
  - `permission-and-privacy.md`、`kernel-system-config.md`、`protocol-open-internet.md` 已更新；
  - `design/arch/BNS 去中心的名字系统.md` 里的 `.well-known/doc.json` 改为 `user.json`。

验证：

- `cargo test -p system_config`：56 过。新增断言：发布的资料能被 name-client `ParsedDocument` 解析，类型匹配 `user`，带 revision。
- `cargo test -p msg_center`：298 过。跨 Zone 资料的三条单测，后台写入挪到提交后连跑 10 次、最终版本连跑 6 次都过（之前约一半失败）。“接受后不被旧缓存覆盖”和“非好友也跟随”两条，在去掉对应改动后都会失败。
- Desktop：
  - Deno `object-presentation.test.ts` 12 过；
  - 改动文件 eslint 干净；
  - `pnpm check` 在本次改动范围内无错误。当前树里 `aiworkspace/ui/table/` 有别处进行中的改动，会报 TS 错误。
- e2e：
  - mock 后端：messagehub 等 6 个 spec 的 7 个失败，在还原本次文件后仍失败，是既有问题。
  - AIWS 真实后端：3 个失败同样在还原后存在。
- 真实 Zone DV（`src/frame/desktop/tests/dv/cross-zone-avatar.spec.ts`，未提交）：4 条全过，17.8 分钟。
  - 环境：VM 302 bob、303 charlie 的 system_config、msg_center 换成本树构建；charlie 另换了 Desktop web 和 12-14 07:48 的 aiworkspace。
  - 资料：两个 Zone 的 `type=user` 都带 bob 的头像；设为不公开后读不到，恢复后又有。
  - 群：消息旁和成员列表都显示 bob 的头像。
  - 好友：请求、双方联系人都显示头像；bob 换头像后 597 秒到达 charlie 的联系人。
  - AIWS：头像栏双向显示头像，人员字段也显示。

遗留：

- 资料的附加字段 `extra` 会由用户所在的 Zone 按 DID 对任何人发布；control-panel 把邮箱、电话存在这里，默认公开。别的 Zone 转发时会去掉。目前没有修改隐私设置的界面。
- 清除头像后，别的 Zone 联系人里的旧头像不会被清掉：资料里没有头像时不覆盖。
- Message Hub 打开时如果联系人里是旧头像，这次打开触发的后台更新要下次加载才显示，因为 Desktop 不监听联系人变更事件。
- `commit_dispatch_records` 用延迟事务先读后写，任何并发写入都会让它立即失败（返回 503，由发送方重试）。这是既有问题，并发投递本身也会碰到。
- msg-center 刚启动的约 3 秒内，它对外的调用被拒（“ordinary session tokens must be issued by verify-hub”），发好友消息、建群都会失败。DV 部署后立即跑时碰到，未查。
- aiworkspace 现在不能从树构建（别处进行中的改动），DV 用的是 12-14 07:48 的构建。
