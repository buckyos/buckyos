# 消息验签用签名时的公钥（#823）TODO

状态：2026-12-09 立项，未实施。请 owner 先看 §8 待裁决。

来源：
- buckyos issue #823「加入群聊后，页面显示加入成功，但是列表里看不到群」，以及附带的 msg_center、cyfs_gateway 日志。
- buckyos-base `doc/resolve-did重构-TODO.md` D1。
- buckyos-base `doc/http_did_resolver_api.md` §7。
- cyfs-gateway `doc/BNS/BNS-API.md` §3.6。

源码基线：buckyos `aafc68a37`、buckyos-base `bbc4417ab`、cyfs-gateway `9e8eb041f`、cyfs-ndn `6a5f843e1`。

涉及仓库：

| 仓库 | 改什么 |
| --- | --- |
| cyfs-gateway | bns-server 的 `/1.0/identifiers` 实现 `versionTime` / `versionId`，包括设备槽位（`type=device`） |
| buckyos | buckyos-api 的 `CustodyResolver` 带上版本；msg_center 验签传入签名时间；入群同步不因一条消息卡死；Zone resolver 对 Zone 外名字的版本查询改回 503；Desktop 申请入群时检查 `sync_pending` |
| buckyos-base | 预计不改。name-client 的版本查询、推导规则、501 的处理都已经实现，实施时只做核对（§3.2） |
| 部署 | bns.buckyos.ai 升级 bns-server，必须先于 Zone 侧发布 |

## 0. 要解决的事

#823 中，song 的 Zone 加入了 `did:bns:developer.buckyclub`。界面显示“加入成功”，但群列表里没有这个群。msg_center 从 12-10 12:12 首次同步起，就一直报 `invalid-signature`，三个小时后仍在重试同一个错误。

根因已经用 BNS 的历史文档确认（`document.get_version`）：

| 文档 | 版本 | 签发时间（北京时间） | `#main_key` |
| --- | --- | --- | --- |
| `weiqiushi` 的 `ood1` 设备文档 | v1 | 10-28 20:34 | `kwARbrrHVPvoVMg-74-9Y6jXMdF8gQsY7o91jjhBcCI` |
| `weiqiushi` 的 `ood1` 设备文档 | v2（当前） | 12-09 16:15 | `0Xh74TCT8XvYsdCwc0DgWFf5e_yEcOIp8zIuuZSsmzk` |
| `weiqiushi` 的 owner 文档 | v1、v2 | 两版公钥相同 | `qgUm1iLZ6Wqm52ujKD3NRhRBvX-sfaFPrUrM34O_cIA` |

weiqiushi 在入群前一天重装了 OOD：owner 没变，设备密钥换了。他在 12-09 之前往群里发的消息是用 v1 的密钥签的。群 host 收到这些消息时验签能通过，因为那时 v1 还是当前版本。song 入群后拉取历史消息，验签时取的是 v2 公钥，所以对不上。

之后每个新成员入群都会遇到同样的问题，任何成员重装 OOD 都会触发。

要做三件事：

1. 验签用签名那一刻的公钥（§2.1–§2.4）。这是根治。
2. 群同步时，一条消息有确定的验签失败结论，不能拖垮整个群（§2.5）。
3. 前端如实显示“已加入、还在同步”（§2.6）。

## 1. 现状（按基线核对）

### 1.1 设计已经覆盖，name-client 也已实现

- name-client 有 `Revision::Closest { before_iat }`，含义是“iat 严格早于 `before_iat` 的最近一个已发布版本”。公开接口是 `name_client::resolve_did_revision(did, doc_type, revision)`。
- `BnsProvider` 会把 Closest 转成 HTTP 查询参数 `versionTime=`。
- resolve-did 重构 D1 和 resolver API §7 写明：JWT 验签用 `closest(iat)` 取签发时的文档。
  - §7.3：查询时间晚于当前版本的 `latestIat` 时，客户端直接从 current 回答推导出结果，不发版本查询。所以新消息验签不会多一次请求。
  - §7.4：resolver 返回 501 时，客户端归一为 Unknown，**不回退**到用当前版本验签。
- 旧版本的作废机制已经有了，见 `validate_device_slot`（cyfs-gateway `bns-server/src/lib.rs`）：
  - owner 文档的 `valid_iat`：签发时间不晚于它的设备文档、Zone 文档都算 revoked；
  - 名字级的 `min_document_iat`：签发时间早于它的文档算 revoked。

  所以“旧私钥泄露后被拿去倒填时间”的情况，由 owner 抬高撤销线来处理。不需要为本 TODO 新加机制。

### 1.2 断点一：验签方只取当前版本

- msg_center 的 `verify_signed_message_with`（`src/frame/msg_center/src/cyfs_dispatch.rs`）调用的是 buckyos-api 的 `resolve_signer_key(resolver, kid)`。
- `CustodyResolver::resolve(did, doc_type)`（`src/kernel/buckyos-api/src/cross_zone_auth.rs:81`）没有版本参数。它的实现 `NameServiceResolver` 调 `name_client::resolve_did`，永远取 Current。
- `resolve_did_revision` 在 buckyos、cyfs-ndn、cyfs-gateway 中都没有调用方。
- `verify_signed_message_with` 有 4 个调用点：

| 调用点 | 场景 | 能拿到的时间 |
| --- | --- | --- |
| `cyfs_dispatch.rs:424` | 跨 Zone 直接投递，收件方验签 | `msg.created_at_ms` |
| `group_service.rs:3713` | 群 host 接收成员发言 | `msg.created_at_ms` |
| `group_http.rs:387` | 群 host 的 HTTP 发言入口 | `msg.created_at_ms` |
| `group_sync.rs:245` | 入群成员从 host 拉消息对象（#823 就卡在这里） | `msg.created_at_ms`；changes / inbox 条目里还有 host 记录的 `accepted_at_ms` |

- `resolve_signer_key` 还被跨 Zone 登录断言用到（`cross_zone_auth.rs:626`）。登录断言是现签的，用当前版本是对的，不改。

### 1.3 断点二：服务端不回答版本查询

- bns-server `/1.0/identifiers` 只要带 `versionId` 或 `versionTime`，一律返回 501 `historicalQueryNotSupported`（`bns-server/src/lib.rs` 约 1024 行）。注释里说读投影没有保留完整的事件日志索引。
- 实际上 indexer 的 `bns_documents` 表按 `(name, doc_type, version)` 保存了每一个历史版本，`document.get_version` 能读出来。#823 的证据就是这样查到的。缺的只是“按 iat 找版本”：iat 在内联文档里，表里没有 iat 列。
- 设备槽位（`did:bns:ood1.weiqiushi?type=device`）由 bns-server 把 `ood1` 文档、Zone 文档、owner 文档三者对照校验后投影出来。实现 versionTime 时，这三份文档要按同一个时间点来取（§2.2）。
- Zone resolver（`src/kernel/sys_config_service/src/zone_did_resolver.rs`）对任何版本查询都返回 501，包括 Zone 外的名字。按它自己文件头的状态码约定，Zone 外的名字应该返回 503（“没有意见”），让客户端去问 BNS。

### 1.4 一条消息卡住整个群

- 在 `group_sync.rs` 的 `pull_joined_page` 里，对每条待取消息调用 `route.object(...).await?`。任何一条失败，整页都作废，`joined_groups` 和 `owner_sessions` 一行也不写。
- 补偿任务大约每 14 分钟重试一次，每次都卡在同一条消息上，永远不会成功。
- 失败日志只有原因（`invalid-signature`），没有 obj_id 和 kid，看不出是哪条消息出的问题。

### 1.5 前端

- 后端对“接受邀请”和“申请入群”都会返回 `sync_pending`（`group_remote.rs:679`）。
- 接受邀请的路径会检查它，并提示 `network.error.group-sync-pending`（`store.ts:1856`、`realBackend.ts:308`）。
- 申请入群的路径（通过链接或搜索加入，`group.request_join`）只看 `state`，不看 `sync_pending`，于是直接显示“加入成功”（`realBackend.ts:269`、`store.ts:1795`）。#823 走的就是这条路径。

## 2. 方案

### 2.1 验签时间点

签名时间取 `msg.created_at_ms / 1000`，查询 `closest(签名时间 + 1)`。加 1 秒是因为 Closest 的语义是“严格早于”：设备文档和消息在同一秒签发时，不加 1 秒就查不到。这条惯例沿用设计稿 §6。

- **新消息**：签名时间晚于当前版本，由 §7.3 推导出结果，不增加请求，行为和现在一样。
- **旧消息**：真正去查历史版本，拿到签名当时的公钥。
- **泄露后换密钥**：owner 抬高 `valid_iat` 或 `min_document_iat`，旧版本变成 revoked，用旧密钥签的消息（包括倒填时间的）都验不过。

群同步这一处，还可以改用 host 记录的 `accepted_at_ms`（见 Q1）。

### 2.2 bns-server 实现版本查询（cyfs-gateway）

- `versionTime=T`：从当前版本往回按版本号读 `get_document_version`，解出内联文档的 iat，选 iat 小于 T 的最大一版。
  - 回答带 `selectedVersion = { iat, docHash, published: true }`、`boundaryConfirmed: true` 和 `latestIat`（resolver API §7.2）。
  - T 早于第一版时返回 `selectedVersion: null`。
- `versionId=iat`：精确命中该 iat 的版本（§7.1）。
- 一个名字的版本数很少（weiqiushi 是 2），线性回扫就够，不加 iat 列，也不做迁移。如果以后版本数多了，再考虑加索引。
- 设备槽位：`ood1` 文档和 Zone 文档都取 `closest(T)`，校验仍走 `validate_device_slot`。
  - owner 文档取当前版本，因为它的 `valid_iat` 就是撤销线（§7 开头：当前 owner 决定撤销线）。
  - 两份文档各自落在什么版本，要在回答里体现。docHash 取设备文档那一份。
- `document.get_version` 的 kRPC 接口不变。

### 2.3 Zone resolver（buckyos）

Zone 外名字的版本查询返回 503，让客户端去问 BNS。Zone 内名字仍然返回 501，因为 Zone 自己不保存历史。这一点是否改，取决于 §3.2 的核对结果。

### 2.4 验签方带上时间（buckyos）

- 给 `CustodyResolver::resolve` 加一个参数 `revision: Revision`，并改掉 `NameServiceResolver`、`StaticCustodyResolver` 和 homestation 的 `StaticDirectory` 三个实现。
- 新增 `resolve_signer_key_at(resolver, kid, signed_at)`。原来的 `resolve_signer_key` 继续取当前版本，供跨 Zone 登录使用。
- `verify_signed_message_with` 改用 `resolve_signer_key_at`，时间按 §2.1 取。
- `check_custody` 仍用当前的 principal 文档。它回答的是“这个设备现在能不能代表这个人”。设备所属的 Zone 取自签名时的设备文档，这是有意为之。
- 历史查询拿不到答案（501 或超时）时，按现有约定报 `signing-key-unavailable`，可以重试。不回退到用当前版本验签。

### 2.5 入群同步（buckyos msg_center）

- 失败分两类：
  - **确定失败**：`invalid-signature`、`unknown-signing-key`、`signer-mismatch`、`joined-object-identity-mismatch`。
  - **可重试**：`signing-key-unavailable`、网络错误。
- 确定失败的消息跳过：记录 obj_id、kid、原因，session 的 seq 照常推进，群和其他消息照常写入。跳过的消息怎么显示见 Q2。
- 可重试的仍然整页重试。
- 所有验签失败的日志都带上 obj_id 和 kid。

### 2.6 前端（buckyos Desktop）

`requestJoin` 和 `store.requestGroupJoin` 按“接受邀请”路径的做法处理：`state=active` 且 `sync_pending=true` 时，不显示“加入成功”，改为提示还在同步。

`network.error.group-sync-pending` 现在的文案是“Your invitation was accepted…”，只适用于邀请。申请入群需要单独一条文案，按 9 种语言补齐。

## 3. 任务

### 3.1 cyfs-gateway

- [x] bns-server：`versionTime` / `versionId` 用于 owner、zone 和自定义 doc_type。
- [x] bns-server：`type=device` 的设备槽位按 §2.2 处理。
- [x] bns-server 测试：
  - 两版设备文档，查询时间分别落在 v1 之前、v1 与 v2 之间、v2 之后；
  - 查询时间正好等于 v2 的 iat（因为是严格早于，结果应为 v1）；
  - `valid_iat` 覆盖 v1 时，v1 应为 revoked；
  - 名字释放后重新注册（不同 lineage）。
- [x] 更新 `doc/BNS/BNS-API.md` 中“`versionId` / `versionTime` 当前未实现”那一段。

### 3.2 buckyos-base（核对，预计不改）

- [x] 确认：Zone locker 返回 501 或 503 时，name-client 仍会继续问 bns-provider，Closest 能拿到 BNS 的回答。结果决定 §2.3 改不改。
- [x] 确认：设备文档的 Closest 回答经 `verify_document` 校验后能被选中，没有 owner 回答方面的阻碍。

### 3.3 buckyos

- [x] buckyos-api：`CustodyResolver` 增加 revision 参数，新增 `resolve_signer_key_at`，并更新三个实现。
- [x] msg_center：`verify_signed_message_with` 传入签名时间。如果 Q1 选 `accepted_at_ms`，`group_sync.rs` 把它传进去。
- [x] msg_center：`pull_joined_page` 按 §2.5 区分确定失败和可重试。
- [x] msg_center 测试：
  - K1 签名 → 设备文档换成 K2 → 旧消息仍能验过；
  - K2 生效后才用 K1 签的消息验不过；
  - 抬高 `min_document_iat` 后旧消息验不过；
  - 历史查询返回 501 时报 `signing-key-unavailable`；
  - 入群拉到一条坏消息时，群照样出现，其余消息都在。
- [x] Zone resolver：按 §2.3 处理（视 §3.2 的结果）。
- [x] Desktop：申请入群检查 `sync_pending`，新增文案（9 种语言）。

### 3.4 部署

- [ ] bns.buckyos.ai 升级 bns-server，并用 #823 的数据验证：`did:bns:ood1.weiqiushi?type=device&versionTime=1796804116` 应该返回 v1 的密钥 `kwARbr…`。

## 4. 验收

- [ ] bns.buckyos.ai 上按 §3.4 查询得到 v1 的密钥。
- [x] PVE 三 Zone 环境（VM 300–303）（12-10 通过，记录见 §9.5）：
  1. A 建群，B 加入并发几条消息；
  2. B 的 OOD 重新激活，换设备密钥；
  3. C 加入；
  4. C 的群列表里有这个群，B 换密钥前后的消息都在，日志里没有验签失败。

  这一步依赖 DV 环境的 BNS 已升级，或者用本地 bns-server。
- [ ] #823 本身：song 的 Zone 升级后，原来卡住的 developer.buckyclub 群能同步出来。不需要重新入群，补偿任务会自动重试。
- [ ] 回归：
  - 跨 Zone 登录仍取当前版本；
  - 新消息的验签请求数不增加（由推导得出）；
  - 申请入群在同步未完成时显示“还在同步”。

## 5. 发布顺序与兼容

1. 先升级 bns.buckyos.ai。旧客户端不发版本查询，不受影响。
2. 再发 Zone 侧（buckyos-api、msg_center、Zone resolver）。

   如果 Zone 侧先发、BNS 还没升级，旧消息的报错会从 `invalid-signature` 变成可重试的 `signing-key-unavailable`。§2.5 照样会把群同步出来，只是这类消息会一直重试，不会被跳过。

3. Desktop 的改动和 msg_center 无关，可以单独发。
4. 只读查询，不涉及数据迁移。

## 6. 不做（以及不加的机制）

- 不在 msg_center 里缓存“历史公钥”，历史只由 BNS 回答。
- 不让群 host 重新签名，也不让 host 出具“我当时验过”的证明（见 Q1 的另一种选择）。
- 不为泄露场景新增撤销机制，沿用 owner 的 `valid_iat` 和名字的 `min_document_iat`。
- 不给 `bns_documents` 加 iat 列。

## 7. 顺带发现，不在本 TODO

- 报告者那台机器上，cyfs_gateway 是 261207（`f17e06e4e`），msg_center 是 261208（`ae3307d7e`），说明组件只升级了一部分。
- 报告者的网关通过 RTCP 连 buckyclub 时握手失败：对方在 HelloAck 之前就断开了。HTTP 兜底后登录成功，所以这不是 #823 的原因，但 buckyclub 可能还在跑旧网关。
- 公网上直接解析 `did:bns:ood1.weiqiushi`（不带 `type`）返回“BNS name is not registered”，带上 `type=device` 才能解析出来。子名字缺省类型时，按 resolver API 的约定应返回 `ambiguousDocType` 或按设备处理，而不是“未注册”。

## 8. 待 owner 裁决

| # | 问题 | 建议 | owner 答复 |
| --- | --- | --- | --- |
| Q1 | 群同步验签用哪个时间 | 统一用消息自带的 `created_at_ms`，4 个调用点同一套规则，泄露场景靠 owner 的撤销线兜住。另一种做法是群同步改用 host 记录的 `accepted_at_ms`：发送方没法倒填这个时间，但这等于信任 host 的时钟，而且只有群同步拿得到这个值 | |
> 按推荐
| Q2 | 入群时验不过的历史消息怎么显示 | 直接跳过、不显示，只记日志。另一种做法是显示一条“这条消息无法验证”的占位，需要新的消息状态和 UI | |
> 不显示，但是在群的信息里有“本群包含无法验证的消息”，可以通过一个开关展开查看
| Q3 | 已入群成员会不会受影响 | 不用补救。他们当时验签时用的是当时的密钥，已经存下的消息不会重新验签。只有新入群、或者清空后重拉的成员会遇到 | |
> 按推荐
| Q4 | Zone 侧是否等 BNS 升级后再发 | 不等。Zone 侧先发也安全（§5），而且 §2.5 和 §2.6 本身就能让 #823 的群先出现在列表里 | |
> 按推荐

## 9. 实施记录（12-09，未提交、未部署）

### 9.1 §3.2 核对结论

- Zone locker 对版本查询返回 501 还是 503，name-client 都归为 Unknown，继续问 bns-provider，Closest 能拿到 BNS 的回答。所以 §2.3 不改：Zone resolver 对版本查询仍返回 501。
- 设备槽位的 Closest 回答能被选中：bns-server 测试 `did_resolver_device_slot_versions_follow_key_rotation` 直接用 name-client（`resolve_did_ex` + `select_or_error`）验证过。撤销线覆盖旧版本时，name-client 报错，不选中旧版本。
- buckyos-base 没有改。cyfs-gateway 锁定的 buckyos-base 是 e1ddc24，此后的提交没有动到解析路径。

### 9.2 改动

cyfs-gateway：
- `bns-server/src/lib.rs` 实现 `versionTime` / `versionId`。
  - owner、zone 和自定义 doc_type：沿 `previous_version` 往回读。遇到撤销标记或 lineage 起点就停，选中的版本再过一遍 `validate_resolver_document`。
  - 设备槽位：设备文档和 Zone 文档各取 `closest(T)`，owner 文档取当前版本，用 `validate_device_slot` 校验。
  - 回答带 `selectedVersion`、`boundaryConfirmed`、`latestIat` 和 `slotVersions`。
  - 历史版本被撤销或无效时，回答 `selectedVersion: null`，原因写进 warning，不改类型级状态。
- `bns-server/src/tests.rs` 用两个测试替换了原来的 501 测试，覆盖 §3.1 列的各项。
- 文档：`doc/BNS/BNS-API.md`、`doc/BNS/BNS-release-notes.md`。

buckyos：
- buckyos-api `cross_zone_auth.rs`：
  - `CustodyResolver::resolve` 增加 `revision` 参数。
  - `NameServiceResolver` 查非当前版本时，同一轮里先查 current，再查指定版本。名字服务给出了结论（选中一版、那时没有、类型已不存在）算 `NotFound`，其余算 `Unavailable`。
  - `StaticCustodyResolver` 按 iat 保存多个版本，新增 `with_history_unavailable`。
  - 新增 `resolve_signer_key_at`、`signer_key_before`。
  - homestation `StaticDirectory`、msg_center 测试里的 `SlowResolver` 同步修改。
- msg_center `cyfs_dispatch.rs` 的 `verify_signed_message_with`：
  - 先用当前公钥验签。
  - 验不过、且当前设备文档签发于 `created_at_ms/1000 + 1` 之后，再取 `closest(created_at_ms/1000 + 1)`。
  - custody 用决定结果的那份设备文档检查，先于签名结论报告，和原来的报错顺序一致。
  - 所有验签失败的日志都带 obj_id、from、kid。
- msg_center `group_sync.rs`：
  - 确定失败：跳过这条，seq 照常前进，记进 `JoinedGroupState.unverified`。最多保留最新 100 条，正文只存前 1000 字；宿主撤回后从列表删除。
  - 可重试：见 §9.3 第 2 条。
- Desktop：
  - `requestJoin` 和 `store.requestGroupJoin` 遇到 `sync_pending` 时报 `group-join-sync-pending`。英文、中文和 8 个 json 语言（共 10 种）都加了文案。
  - 加入对话框遇到这个结果时用提示语气，并收起加入按钮。
  - 群信息面板在成员列表下显示“本群包含无法验证的消息”和条数，开关打开后按新到旧列出：自称的发送者、时间、正文、原因。
- 文档：
  - `src/frame/msg_center/doc/group-v2-backend.md`、`group-v2-storage.md`；
  - Desktop 的两份 `UI_DATAMODEL.md`；
  - `doc/zh_CN/protocol-open-internet.md`：BNS 回答历史查询，并从“规划”里去掉这一项。

### 9.3 与本 TODO 的偏差（请过目）

1. **验签不是直接调用 `resolve_signer_key_at`。** 实际做法是先用当前公钥，验不过、且当前文档签发于消息之后，才查历史版本。
   - 这样做的理由：
     - 新消息不多发一次请求，不依赖 §7.3 的推导；
     - 有些旧消息当前公钥就能验过，比如设备文档只是重签、密钥没变。BNS 还没升级时，严格按签名时间查会把这类消息变成 `signing-key-unavailable`，现在不会。
   - 代价：用当前密钥签、但把时间倒填到当前文档之前的消息也能验过。签名者是当前合法的设备，custody 也按当前文档检查，所以没有放宽什么。
   - `resolve_signer_key_at`（严格按签名时间取）仍然保留。
2. **§2.5 的“可重试的整页重试”改成了“停住出问题的那个 Session”。**
   - 这条消息之前的消息和其他 Session 照常写入，群出现在列表里。
   - 本页游标不前进，本次同步报错，入群答复里 `sync_pending=true`。
   - 补偿调度会重拉；宿主推来的新消息因为游标对不上，会转为拉取，不会越过停住的那条。
   - 原因：§5 和 Q4 的前提是“Zone 侧先发时群照样能同步出来”，整页重试做不到。
3. **Q2 的记录存在 `JoinedGroupState` 的 JSON 里**（可选字段 `unverified`）。
   - 没加表、没加列，所以没有升 msg-center 的库版本，也没改 readers.toml。
   - 依据：AGENTS 列出要升版本的是加表、加列、加必填字段。这个字段是可选的，旧版本读到会忽略（该结构没有 `deny_unknown_fields`）；node_updater 的 msg-center reader 只校验表结构。
   - 如果 JSON 里加可选字段也要升版本，请告诉我。
4. **记录的内容是消息自称的，未经验证**：发送者、时间、正文前 1000 字。附件不保存。
5. **群信息的开关只有他 Zone 托管的群会出现。** 本 Zone 托管的群，消息在接收时就验签，不会产生这类记录。
   - 数据在打开群信息时读取。同步之后新记下的，要重新打开群信息才能看到。

### 9.4 验证

- cyfs-gateway：`cargo test -p bns-server` 全过。
- buckyos Rust：
  - `cargo test -p buckyos-api`：542 个通过，包括新测试 `signing_keys_are_taken_at_the_signing_time`。
  - `cargo test -p homestation`：全过。
  - `cargo test -p msg_center -p verify_hub -- --test-threads=1`：291 个和 53 个，全过。
  - msg_center 新增两个测试：
    - `joining_after_a_key_rotation_verifies_history_with_the_keys_of_its_time`：先模拟 501，群出现、Session 停住；再提供历史，旧消息用 K1 验过，K2 生效后用 K1 签的消息被跳过并记录，重复同步不重复记录。
    - `revoking_the_old_documents_rejects_what_the_old_key_signed`：旧文档被撤销后，K1 签的消息报 `unknown-signing-key`，群和新消息都在。
  - 并行跑时 `post_send_wakes_the_delivery_pump` 偶发失败：它要求一个进程级的唤醒信号 50 ms 内不响，别的测试一投递就会响。单跑和串行都过，与本改动无关。
- Desktop：
  - `tsc -b` 通过；改动文件的 eslint 通过。
  - `tests/datamodel/messagehub-invitation.test.ts`：10/10 通过，其中新增两项。
    - 这个文件经 store 间接引入了 `SelectDialog.tsx` → `files.css`，Deno 加载不了 CSS。改动前就跑不起来，`messagehub-group-access.test.ts` 也一样。
    - 本次是用临时 import map 把 CSS 换成空模块、加 `--no-check` 跑的。
  - Playwright（mock）：新用例“无法验证的消息”通过，截图核对过。`messagehub-group` 和 `my-network` 两个 spec 共 25 个用例，23 个通过。
    - 没过的两个是 `message relations…` 和 `My Network › load failure retries…`。在干净的 HEAD 上同样失败，与本改动无关。
- 没做：
  - §3.4 部署 bns.buckyos.ai（动线上要先问）；
  - #823 实地验证（PVE 三 Zone DV 已在 12-10 做，见 §9.5）；
  - `NameServiceResolver` 把名字服务的结论映射成 `NotFound` / `Unavailable` 的那段，没有直接的单测。bns-server 测试只覆盖了 name-client 对回答的选择。

### 9.5 PVE 三 Zone 验收（12-10）

**环境**

- VM 300–303 全新安装：buckyos f8f9362ad，cyfs-gateway 582f557d。SN 上的 bns_dv 就是本次的实现。
- 为什么重装：VM 上原有的数据早于 ver0，新的 msg_center 拒绝读取，启动时报“pre-release build … uninstall completely”。
  - 重装前给四台打了快照 `pre_823_20261210`，原来的开发期状态还能恢复。
  - 然后回滚到 `init`，再 `ssotest install`。
- `~/buckycli` 里 alice、bob、charlie、dave 的种子环境也早于 ver0：`start_config.json` 是旧格式，没有 schema。
  - 按 `src/dev_configs/readme.md` 的做法，用新环境把 OOD 和 SN 一起重新生成。
  - 旧目录改名为 `*.bak-pre823`。
  - 密钥是确定性的，所以 owner 密钥和设备密钥都没变，只有文档的 iat 变了。
- 装好后打了快照 `installed_20261210`。

**换钥的做法**

把 bob 的 OOD 当作重装处理：owner 密钥不变，换一把新的设备密钥 K2。

- 新文档：用 `make_config.ts` 的 `buildUserEnv` 生成，只把设备密钥换成新的，得到 owner、zone、boot、ood1、device_mini_doc 一整套文档。
- 发布：经 bns_dv 种子的 `apply_mutations` 发布为第 2 版，第 1 版留作历史。
- bob 本地：身份文件换成新的，然后重启 BuckyOS。
- 没有走 node_active 的激活流程。

换钥后 BNS 的回答：
- 当前版本是 K2，iat 1796927724。
- `versionTime=1796927710` 和 `versionTime=1796927724` 都返回 v1（K1，iat 1796927160）。后者正好等于 v2 的 iat，说明“严格早于”生效了。
- `versionTime=1796927725` 返回 v2。

bob 自己 Zone 的 resolver 对 `did:bns:ood1.bob` 回答 K2：node_daemon 重启时会重新登记 `devices/ood1/doc`。

**结果**（按脚本的阶段）

1. **建群、K1 消息。** alice 建 G1、G2。bob 用邀请链接加入两个群，各发 3 条，签名的 kid 是 `did:bns:ood1.bob#main_key`。alice 各发 1 条。
2. **换钥后。**
   - 跨 Zone 登录用 K1：alice、charlie 都拒绝，报 `assertion signature does not verify`。用 K2：两边都签发会话。
   - bob 用 K2 在每个群各发 2 条，宿主第一次就接受了。
3. **BNS 未升级时入群。** SN 换回改动前的 bns_dv，版本查询返回 501。charlie 用邀请链接加入 G2：
   - `request_join` 返回 `active`，`sync_pending=true`；
   - G2 在 charlie 的群列表里；
   - 没有记录无法验证的消息；
   - K1 消息没有出现。
   - 日志有两行：
     - `signed message cymsg:494afa5f… from did:bns:bob (kid did:bns:ood1.bob#main_key) rejected: signing-key-unavailable (… bns-provider: 此来源不支持指定版本/closest 查询 …)`
     - `holds session … at message cymsg:494afa5f…`
4. **BNS 升级后。** SN 换回新的 bns_dv。
   - 约 2 秒后，charlie 的 Zone 自己重拉成功。这时距初次失败约 23 秒。
   - seq 4–9 按原顺序写入：3 条 K1、alice 的 1 条、2 条 K2。
   - 此后没有验签告警。
5. **§4 第 3、4 步。** 先重启 charlie 的 msg_center，清掉进程内的解析缓存，再加入 G1：
   - `sync_pending=false`，群在列表里；
   - 3 条 K1、alice 的 1 条、2 条 K2 都在；
   - 没有记录无法验证的消息，日志里没有验签失败。
   - SN 访问日志：这次加入，charlie 对 `did:bns:ood1.bob` 发了 4 次请求。查询串在日志里是脱敏的，看不出哪次是版本查询。3 条 K1 消息共用了一次历史查询。
6. **加入后的新消息。** bob 再发 1 条，约 3 秒推送到 charlie。
   - charlie 对 BNS 的请求是 0 次，也没有验签告警。
   - 这段时间里只有宿主 alice 发了 1 次请求。
7. **Q2：无法验证的消息。**
   - 准备：alice 另建 G3，bob 发 3 条，alice 发 1 条。在 alice 的库里把“G3 bob #2”的签名换成随机字节，模拟宿主存了坏消息。
   - charlie 加入 G3：
     - `sync_pending=false`，确定失败不会停住同步；
     - `unverified` 里有 1 条，`obj_id`、`invalid-signature`、kid、`from: did:bns:bob`、正文都对；
     - 其余 3 条都在；
     - 再同步一次，仍然只有 1 条记录。
   - 日志两行（拒绝、跳过）都带 obj_id 和 kid。
   - charlie 的真实 Desktop：
     - 对话里没有 #2；
     - 群信息的成员列表下面有提示（界面是英文）“This group contains messages that could not be verified”、开关 Show、“1 not shown in the conversation…”；
     - 展开后是 bob、时间、正文“G3 bob #2”，以及“Signature does not match the sender's key”。
   - 事后已把 alice 库里的签名改回原样。

**对照 §4**

- PVE 三 Zone 第 1–4 步：通过（阶段 1、2、5）。
- 回归：
  - 跨 Zone 登录仍取当前版本：通过（阶段 2）。
  - 新消息的验签请求数不增加：通过，阶段 6 是 0 次。
  - 申请入群在同步未完成时：后端在真实 Zone 上返回 `sync_pending=true`（阶段 3）。Desktop 的“还在同步”提示只在 mock 和 datamodel 测试里验过，没有在真实 Zone 上点过，所以“回归”一项没有打勾。
- 还没做：升级 bns.buckyos.ai 和 #823 实地验证（动线上要先问）。

**结束时的状态**

- VM 300–303 已关机。
- 当前盘上的状态是“bob 已换钥（K2）、G1–G3 在”。
- SN 的 `bns_seed_docs/bob` 是 K2 版，原件在 `bns_seed_docs.bob.bak-823`。
- 要回到干净的安装，恢复快照 `installed_20261210`。
