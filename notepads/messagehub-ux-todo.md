# MessageHub 使用体验改进 TODO

## 1. 添加好友和加入群都支持输入名字或域名

- [ ] 两个入口复用同一套输入识别。输入部分名字时，通过 BNS 模糊搜索候选。每项显示名称和 DID，添加好友时显示可添加的对象，加群时只显示群。由用户选定目标后再发出好友请求或进入加群流程。
- [ ] 输入普通域名（如 `alice.example.org`）时，直接按 `did:web:alice.example.org` 查找。沿用现有的 BNS 桥接域名解析规则，保留完整 DID 和群邀请链接入口。
- **验收**　准备两个名称相近、尚未添加的 BNS 对象，输入部分名字能找到两者，选中第二项后操作落在第二个 DID 上。用裸域名与完整 DID 查找同一对象，结果一致。没有匹配时显示空结果。
- **实现入口**　[添加好友](../src/frame/desktop/src/components/network/AddFriendDialog.tsx)、[加入群](../src/frame/desktop/src/components/network/JoinGroupDialog.tsx)、[contact.lookup 输入解析及候选查询](../src/frame/msg_center/src/contact_lookup.rs)。

## 2. 建群时可按群名生成短 DID，也可手工修改

- [ ] 建群表单提供「短 DID」输入框。用户可以采用群名生成的建议值，也可以直接输入或手工修改。编辑时同步预览所属 Zone 下的完整 DID。用户手工填写后，再改群名应保留手填值。提交时将输入框的最终值传给 `group.create` 的 `group_id`，沿用服务端子标签校验和现有的自动分配选项。
- **验收**　群名填 `reading-club`，将建议的短 DID 手工改成 `books`，再将群名改为「周末读书会」。确认短 DID 仍为 `books`，完整 DID 的预览、建群返回值和群资料一致，复制该 DID 能搜到群。手填值不合法或被占用时提示修改，并保留已填信息。建群后改显示名，原 DID 仍可用。
- **实现入口**　[建群表单](../src/frame/desktop/src/app/messagehub/GroupDialogs.tsx)、[群创建服务](../src/frame/msg_center/src/group_service.rs)。

## 3. 建群时可选择入群验证方式

- [ ] 默认选中「仅管理员邀请」。选「凭口令加入」时，创建者可设置口令，并选择长期有效或指定到期时间。用户通过名字、域名或 DID 找到该群后，可在加群界面输入口令。
- [ ] 由群宿主验证入群方式、口令和有效期，再写入成员记录。公开群资料仅返回加入所需的提示信息，口令明文不得写入公开群文档或日志。
- **验收**　默认建群后，普通成员无法自行邀请新人入群，未获邀请者也无法直接加入。切换到口令模式后，正确且有效的口令能加入；空口令、错误口令、已到期口令均不能产生新成员。长期有效和限时两种设置均覆盖，已有成员不因口令到期被移出。
- **实现入口**　[群策略定义](../src/frame/msg_center/src/group_types.rs)、[入群验证](../src/frame/msg_center/src/group_service.rs)、[加群表单](../src/frame/desktop/src/components/network/JoinGroupDialog.tsx)。覆盖本 Zone 和已有的跨 Zone 加群路径。

## 4. 修正群成员列表中自己的头像，并支持点头像看资料

- [ ] 群侧栏按成员 DID 取头像。当前用户配置了头像时，成员列表与自己的个人资料显示同一张图。无头像时使用该成员的占位头像。
- [ ] 盘点 MessageHub 中代表实体的头像，优先覆盖群成员、消息发送者和左侧实体列表。点击头像打开对应 DID 的资料页，包括自己和未加为好友的群成员。头像和整行有不同操作时，点击头像只打开资料，点击行内其他区域仍执行原操作。
- **验收**　在同一群分别点击自己、好友和非好友的头像，逐一核对资料 DID。在实体列表点头像看资料，点名称仍可切换会话。用键盘也能打开头像对应的资料。
- **实现入口**　[群成员列表](../src/frame/desktop/src/app/messagehub/GroupPanel.tsx)、[头像组件](../src/frame/desktop/src/app/messagehub/HubAvatar.tsx)、[已有的 openProfile 入口](../src/frame/desktop/src/app/messagehub/MessageHubView.tsx)。

## 5. 用只读标签展示 tunnel 的手动会话能力

- [ ] 把实体详情中的 `Allow manual sessions with this entity` 下拉框及其 `Save`、`Saved` 提示替换为只读标签。标签跟随对应 tunnel，显示「支持手动创建会话」或「不支持手动创建会话」。同一实体有多个 tunnel 时，分别展示对应状态。
- **验收**　用两条能力不同的 tunnel 检查标签，并核对实际创建会话的入口。标签读自 tunnel 能力，打开详情不触发策略写入。没有 tunnel 的实体不显示此标签。
- **实现入口**　[实体详情中的 CreationPolicyEditor](../src/frame/desktop/src/app/messagehub/EntityDetails.tsx)、[创建会话的现有判断](../src/frame/desktop/src/app/messagehub/sessionModel.ts)。

## 6. 删除联系人前询问是否同时删除会话

- [ ] 在现有删除确认框内提供「同时删除与此联系人的会话」，默认不勾选。明确操作范围为当前用户与该联系人的会话。排查已报告的现象：删除后立刻出现一条 pending message，以删除前后的消息请求和左侧列表为依据定位原因。
- **验收**
  - 取消后，联系人、会话和左侧列表保持原样。
  - 仅删除联系人后，解除联系人关系，已有会话和历史仍可访问。
  - 同时删除会话后，该实体立即从左侧列表消失。如果当前正打开该实体，退出对应会话视图。刷新或重新进入后，旧会话不会重新出现在列表中。
  - 在没有新来信时，两种删除操作都不会凭空产生 pending message、请求条目或未读数。后续真正收到新消息时，按现有陌生人消息规则处理。
- **实现入口**　[删除联系人确认与执行](../src/frame/desktop/src/components/network/RelationActions.tsx)、[本人侧会话删除 API](../src/frame/desktop/src/app/messagehub/datamodel/sessionApi.ts)。

## 实施记录（2026-12-07）

六项都已实施，**未提交、未部署**，没有在真实 Zone 上验证。

### 做了什么

1. **名字或域名查找**
   - 加好友和加群仍走 `contact.lookup`。部分名字在联系人、本 Zone 用户和本 Zone 可申请加入的群里模糊匹配。可申请加入的群是 `join_policy` 不是 `invite_only` 的群，由 `contact_lookup.rs` 的 `joinable_zone_groups` 查出。
   - 候选每行显示名称和 DID。加好友时，选中哪项就对哪项操作：`AddFriendDialog` 以前总取第一项，已修正。
   - 加群：完整 DID、邀请链接或精确的 BNS 名直接进入预览。其他输入先列出候选群，选中后预览，可以返回候选列表。没有匹配时显示「No group matches.」。
   - 域名规则沿用服务端的 `DID::from_friendly_name` 和桥接规则，没有改。三段及以上的域名按 `did:web:` 查，`<名字>.web3.buckyos.ai` 按 `did:bns:<名字>` 查。
2. **短 DID**
   - 建群表单新增「短 DID」输入框。默认值由群名生成（`suggestGroupId`），手工改过后不再随群名变化。
   - 输入时调用新增的 `group.check_id`，预览完整 DID 并检查是否已被占用。标识不合法或已被占用时就地提示，提交按钮不可用，已填内容保留。清空则由 Zone 自动分配。
   - 最终值作为 `group_id` 传给 `group.create`。
3. **凭口令加入**
   - 新增 `join_policy = "passphrase"`。建群时带 `join_passphrase { passphrase, expires_at_ms? }`，不带到期时间就长期有效。
   - 群主 Zone 的 GroupState 只保存口令的加盐摘要。口令明文不进入配置、配置变更事件、公开群文档和幂等记录。
   - 申请人调用 `group.request_join { passphrase }`，由群主 Zone 核对。空口令、错误口令、过期口令分别报 `passphrase-required`、`passphrase-mismatch`、`passphrase-expired`。口令过期不影响已有成员。
   - 跨 Zone 加入时，申请人的 Zone 把口令转给群主 Zone 核对。
   - 前端：建群表单可以选入群方式，默认「仅管理员邀请」；加群预览里有口令输入框。
4. **头像**
   - 群成员列表、左侧实体列表和消息发送者的头像都可以点开该 DID 的资料，包括本人和非好友。点击头像只打开资料，不触发所在行的操作；用键盘也能打开（`ProfileAvatarButton`）。
   - 本人的头像在群成员、发送者和资料里都用 MessageHub 标题栏的同一张图（`HubProfileContext`）。
5. **tunnel 标签**
   - 删除了按实体保存的创建策略：`policy` / `setPolicy`、`CreationPolicy`、下拉框和 Save 按钮。
   - 实体详情按 tunnel 列出只读标签。是否支持手动创建会话，取自该 tunnel 的 `supportsMultipleSessions && canCreateRemoteSession`。没有 tunnel 的实体不显示这一栏。
6. **删除联系人**
   - 确认框新增「同时删除与此联系人的会话」，默认不勾选。
   - 勾选时，删除联系人后，对本人与对方的每个非群会话调用 `msg.delete_session`。哪些会话属于对方按 MessageHub 的投影归属判断，包括别名。随后该实体移出列表；如果正打开它，视图关闭。
   - pending message 的原因：对方发来的消息请求（REQUEST_BOX）在成为好友后从不结清，删除联系人后又重新作为请求出现。现在成为好友时和删除联系人时，msg-center 都会把这些记录移入 INBOX（`settle_requests_from`），已读状态不变。

主要改动文件：
- msg-center：`group_types.rs`、`group_service.rs`、`group_remote.rs`、`group_http.rs`、`contact_lookup.rs`、`friend_service.rs`、`contact_rpc.rs`、`msg_box_db.rs`。
- Desktop：`GroupDialogs.tsx`、`groupModel.ts`、`JoinGroupDialog.tsx`、`AddFriendDialog.tsx`、`FindPeople.tsx`、`RelationActions.tsx`、`realBackend.ts`、`HubAvatar.tsx`、`hubProfile.ts`、`EntityList.tsx`、`EntityDetails.tsx`、`MessageHubView.tsx`、`sessionModel.ts`，以及两个 store（api 和 mock）。

文档：
- `sdk/zh_CN/app-self-host-group.md`：`group.check_id`、`passphrase`、`join_passphrase`。
- `design/message_hub/Self-Host-Groupv2.md`、`My Network相关协议设计.md`。
- MessageHub 和 network 两份 `UI_DATAMODEL.md`。

i18n：44 个新键，10 种语言都已补齐。

### 验证

- msg-center：`cargo test -p msg_center -- --test-threads=1`，289 通过，0 失败。新增或改过的用例：`a_default_group_admits_only_whom_its_admins_invite`、`a_passphrase_group_admits_only_the_right_unexpired_passphrase`、`the_passphrase_policy_needs_a_passphrase_that_is_still_valid`、`cross_zone_passphrase_join_is_checked_by_the_host_and_not_kept`、`removing_a_former_requester_does_not_raise_a_request_again`。
- Desktop 的 `tsc -b` 通过；改过的文件 eslint 无报错。
- datamodel 单测：46 通过，涉及 group、session、projection、notify 四个文件。当前 HEAD 的 `deno test` 因为 `ContentPreview.tsx` 引入 CSS 而无法加载，这个问题原来就有；这次是用 rolldown 打包（CSS 置空）后再跑的。
- e2e：
  - 新增 `tests/e2e/pages/messagehub-ux-todo.spec.ts`，5 个用例，覆盖第 2–6 项。
  - `my-network.spec.ts` 新增两个用例：一个是按名字或域名加好友；另一个是按名字加群，覆盖两个相近候选里选第二个、空口令、错误口令、过期口令和正确口令，以及完整 DID 和无匹配。
  - 改了 `messagehub.spec.ts`、`messagehub-agent-panel.spec.ts`、`messagehub-group.spec.ts`、`users-agents.spec.ts` 里依赖旧策略下拉框、旧随机群 DID 和「行内只有一个按钮」的断言。
  - MessageHub、My Network、Users & Agents 共 261 个用例：257 通过，失败的 4 个在 HEAD 上同样失败（`messagehub-agent-task` 的工作日志、`messagehub-group` 的 message relations、`messagehub-notify` 的中文标签、`users-agents` 的手机布局）。
  - `tests/e2e/pages` 全量在本树和 HEAD 上各跑一次，都用 4173 以外的端口，所以写死 4173 的几套用例两边都失败。本树多出的 6 个失败里，4 个单独重跑通过；另外 2 个在 HEAD 上单独跑也失败（`desktop.spec.ts` 的切换语言、`zone-link` 的任务栏宽度）。没有发现回归。
- 为验收补了 mock 数据：network mock 新增本 Zone 用户 Davis、`did:web:sam.example.org` 的 Sam，以及 Reading Club（口令 `pages-2026`）和 Reading Circle（口令已过期）；mock 解析名字的规则也改成与服务端一致。

### 待 owner 决定

1. **BNS 全网模糊搜索没有做。** SN 没有按名字前缀列出 BNS 对象的接口，加了还会暴露别人的名字。现在部分名字只在联系人、本 Zone 用户和本 Zone 可申请加入的群里匹配，别的 Zone 的人和群要输入完整名字、域名或 DID。验收里的「两个尚未添加的相近 BNS 对象」是用本 Zone 用户 Dave、Davis 做的。
2. **两段的普通域名会被当成 BNS 名。** 例如 `example.org` 会被当成 `did:bns:example.org`，因为 `from_friendly_name` 把一两段的名字当作 BNS 名，而 `jarvis.alice` 这类子名确实存在，所以没有改。这样的域名要输入 `https://example.org` 或完整 DID 才能找到。是否改成「含点就当域名」由 owner 决定。
3. **口令的强度和管理。**
   - 口令用加盐 sha256 存储，不是慢哈希。
   - 错误口令没有尝试次数限制：失败的请求整体回滚，不留计数。按「先能力再安全」记为风险。
   - 建群后没有更换口令的接口。
   - 跨 Zone 加入时，申请人的 Zone 在收到答复前会把口令明文存在待答复的申请里（`PendingJoinRequest`），用于断线重试。
4. **落盘格式。** GroupState 新增可选字段 `join_passphrase`（`serde(default)`），没有升版本标记，也没有改 `readers.toml`。0.7.0 发布前可以直接这样改；如果 0.7.0 已经发布，要按 ver0 规则补上。
5. **tunnel 的行为变化。** 支持手动建会话的 tunnel，现在不需要先「允许」就能新建会话，也不能再禁止。以前的设置只存在浏览器本地（`LocalRecord.policies`），现在直接忽略，不做迁移。
6. **删除会话的范围和同步。**
   - 删除会话在客户端执行，不删群会话。
   - 另一个已经打开的 MessageHub 窗口，要重新载入后才会去掉被删的会话。这是原有行为：`mergeSummaries` 不会删掉会话。
   - 实体列表在带子项的图标模式下（目前只有 mock 用到），头像仍然是展开子项，不是资料。
7. **部署要求。** 口令加群跨 Zone 时，群主 Zone 和成员 Zone 都要升级到新的 msg-center。
