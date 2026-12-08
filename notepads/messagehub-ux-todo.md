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
