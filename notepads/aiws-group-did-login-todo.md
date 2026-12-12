# AIWS 组里的 DID 直接登录 TODO

状态：2026-12-11 立项，没有实施。同日 owner 答复了 §7 的 Q1、Q2，都按建议，正文已按答复改，没有待答的问题。代码核对基线：buckyos `db00a1e25`。

来源：
- [官网京都故事 TODO](site-group-trip-story-todo.md) 的 T5、T16（§4.2）；
- owner 对 Q2 的答复：“可以选e. 不过实现上是workspace自动完成了对verify-hub的操作，不能让verify-hub反向依赖aiws.”

相关的另外两份 TODO：
- 模板的数据 schema（“同行者”组的成员从模板数据来）：[aiws-scene-template-schema-todo.md](aiws-scene-template-schema-todo.md)；
- 目录控件：[aiws-directory-control-todo.md](aiws-directory-control-todo.md)。

## 1. 要做的事

Maya 的 DID 已经在 Alice 工作区的“同行者”组里。她打开工作区链接，用自己 Zone 的 DID 登录，就能直接进来，不需要 Alice 另发邀请。约束有两条：
- verify-hub 不调 aiws；
- 需要的授权由工作区自动完成。

**这里换了做法。** 父 TODO 的 T5 原来写的是“进组时写好授权和索引，verify-hub 在拒绝 DID 登录的那一步查索引”。核对代码后发现这条路走不通：
- 那一步只处理 Zone 根（control-panel）的登录，请求里没有工作区（[main.rs](../src/kernel/verify_hub/src/main.rs#L2431)）；
- 而且那样签发出来的是根会话，违反了“External 没有根会话”的约定。这条约定有测试守着：`verify_hub/src/test.rs` 的 `did_login_proves_external_identity_without_issuing_root_session`，DV 是 [hybrid-sso-federation.spec.ts](../src/frame/desktop/tests/dv/hybrid-sso-federation.spec.ts#L284-L291)。

新做法见 §3，owner 已同意（Q1）。

## 2. 现状

### 2.1 定向邀请这条链路已经能走通

1. **Alice 发邀请：** aiws 的 `ws.issue_share`（[share.rs](../src/frame/aiworkspace/server/src/share.rs#L9-L75)）。
   - 调用者要是 Account 或 External，并且有 `manage`。
   - 先建一个 `share_entries` 行和一个带随机密钥的 `registered_entries` 行。目标组要存在，而且不能带 `manage` 或 `run`。
   - 再用 aiws **自己的服务身份**调 control-panel 的 `resource.share.issue`。
2. **control-panel 建邀请：** `handle_share_issue`（[resource_share.rs](../src/frame/control_panel/src/resource_share.rs#L431-L551)）。
   - 只接受 aiws、msg-center 的服务会话，或者 App 本身（L62-L84）。
   - 定向邀请的 DID：本 Zone 用户直接收；其他 Zone 的 DID，要求 Zone 开着 `did_login_enabled`，并且能经 NameService 解析到它的主机（L137-L189，会联网）。
   - 回调 aiws 的 `inspect` 取分享人、标题、权限，然后在一个事务里写 system-config 的 `resource_shares/<邀请>` 等记录。`issuer` 是 Zone DID。
3. **Maya 接受邀请：** 邀请页 `sso/SharePage.tsx` 用 `purpose: "share"` 开始 DID 登录。
   - 回调时 control-panel 以 `proof_only: true` 调 verify-hub，只证明 DID，不签发会话（[federation.rs](../src/frame/control_panel/src/federation.rs#L636-L766)）。
   - 证明之后，`handle_share_session`（[share_session.rs](../src/frame/control_panel/src/share_session.rs#L120-L297)）依次做：
     1. 走 `accept_registered_share`：回调 aiws 的 `prepare` 和 `commit`，再写 acceptance（[resource_share.rs](../src/frame/control_panel/src/resource_share.rs#L590-L706)）；
     2. 请 verify-hub 的 `issue_resource_share_session` 签发会话；
     3. 把会话挂在工作区主机的一次性回调地址上。
4. **会话：** 主体是 Maya 的 DID，类型 External，收窄为受限，scope 只有 `aiworkspace`，带 `resource_share = <邀请>`（[main.rs](../src/kernel/verify_hub/src/main.rs#L2560-L2667)）。会话 15 分钟，刷新 7 天，整体最长 30 天。
5. **每次用都核对：** 带 `resource_share` 的令牌，每次校验都会走一遍：
   - verify-hub 读 acceptance；
   - 调 control-panel 的 `resource.share.verify_grant`；
   - control-panel 回调 aiws 的 `resume`；
   - aiws 查 `has_share_grant`：这条邀请已接受，而且 DID 仍是这个组的成员（[entries.rs](../src/frame/aiworkspace/store/src/entries.rs#L351-L358)）。

   不满足就撤销整个会话族。这一路没有缓存，所以撤销是立即生效的。DV 覆盖了这一点（hybrid-sso-federation.spec.ts L292–L311）。

verify-hub 在这条链路上从不直接调 aiws：它只读 system-config，再经 control-panel 回调。所以“verify-hub 不依赖 aiws”这条约束，现有结构已经满足。

### 2.2 不带邀请的 DID 登录

- 工作区页面把未登录的访客送到 Zone 根的 `/login?redirect_url=<工作区页面>`。`LoginPage` 能认出这是工作区页面（`handoffService`，[LoginPage.tsx](../src/frame/desktop/src/auth/LoginPage.tsx#L145)）。
- 选 DID 登录时，`DidLoginForm` 调 `auth.did.begin`，不带 purpose 和邀请，返回地址被改写成 Zone 根的登录页。
- 回调时 control-panel 以 `proof_only: false` 调 `login_by_remote_verify_hub`，目标是 control-panel。
- verify-hub 发现这个 DID 在本 Zone 没有账号，就拒绝：`resource_grant_missing` / `system_login_required`（[main.rs](../src/kernel/verify_hub/src/main.rs#L2523-L2527)）。
- 登录页显示 “You do not have access to this. Contact the person who shared it.”。
- 一次登录的授权码只能用一次，所以 control-panel 不能先证明身份、再换一种方式登录。

### 2.3 aiws 的组和成员

- 成员存在每个工作区的 `local.sqlite` 里：`acl_members(group_id, member, via_entry, added_by, added_at)`。成员可以写用户 id、DID、`*`、`group:<id>` 或 `contact:<owner_did>#<tag>`（[acl.rs](../src/frame/aiworkspace/store/src/acl.rs#L681-L707)）。
- External 的调用者按 DID 精确匹配成员。aiws 不读令牌里的 `resource_share`，按请求里的 `workspace_id` 和这个工作区的 ACL 判权。
- 把成员移出组时，`acl.members` 删掉这一行，并把这个组上这个 DID 的所有 acceptance 标成 `committed=-1`，永远不再生效（[acl.rs](../src/frame/aiworkspace/store/src/acl.rs#L737-L744)）。所以现在“移出再加回”不会恢复访问，DV 的 L292–L296 测的就是这一点。
- 模板和克隆带的权限设计里只有组，没有成员。

## 3. 方案（Q1 已定）

**登录时由工作区按需发一个定向邀请，control-panel 当场替她接受。** 进组时什么都不做；verify-hub 只加一个可选参数。

流程：
1. Maya 在工作区页面被送到 Zone 根的登录页，选 DID 登录。因为是工作区页面，`DidLoginForm` 调 `auth.did.begin` 时带上新的 purpose `workspace` 和工作区页面的地址。
   - control-panel 解析出工作区的主机，让 Maya 本 Zone 的同意页显示这个工作区，不是 Zone 根。定向邀请也是这样做的。
2. 回调时，control-panel 以 `proof_if_unknown: true` 调 `login_by_remote_verify_hub`，这是新加的可选参数。
   - DID 在本 Zone 有账号的，照旧签发根会话，行为不变；
   - 没有账号的，返回 `Verified`（只证明 DID），不再拒绝。

   这是 verify-hub 唯一的改动，它仍然不知道 aiws。
3. 对已证明的 DID，control-panel 调 aiws 新的服务方法 `share.member_invite {workspace_id, did}`。这个方法只许 control-panel 的服务会话调用。aiws 做两件事：
   - 先核对：DID 是这个工作区某个组的**显式成员**（`acl_members` 里有精确的一行），这个组有能力，而且不带 `manage`、`run`。不满足就返回 `not_member`。
   - 已经有一条为这个 DID 发过、仍然有效（`resume` 为真）的定向邀请，就直接返回它。没有的话，就建一个新的定向邀请：收件人是这个 DID，登录方式只有 DID，指向这个组，`created_by` 记工作区 owner（不是 Agent，见 §5），再用现有的方式调 control-panel `resource.share.issue`，返回邀请 id。
4. control-panel 拿到邀请 id，接着走 `handle_share_session` 证明之后的那一段：`accept_registered_share`（回调 aiws 的 `prepare` / `commit`）→ `issue_resource_share_session` → 把会话挂到工作区主机的回调地址 → 跳回工作区。这一段抽成函数，两条路共用。
5. 返回 `not_member` 时，照旧显示现在的提示。

这样做的结果：
- **verify-hub：** 只多一个可选参数，不调 aiws。
- **system-config：** 没有新的 key，不用登记新的 reader。邀请和接受记录都是现有的那几种，而且接受只发生在 Maya 真的用 DID 证明了身份之后，`accepted_at` 的含义不变。
- **撤销：** 照旧。移出组时 aiws 把 acceptance 标成 `committed=-1`，她的会话在下一次核对时失效。
- **加回来：** Maya 重新登录一次，就会发一个新邀请，又能进来；旧会话仍然是死的。这是父 TODO 的 Q2 选 e 带来的行为变化，owner 已同意（本文 Q2），DV 的 L292–L296 要跟着改。
- **Agent 加的成员也一样：** 不管成员是谁加的（模板、向导、Agent、`acl.members`），登录时才发邀请，Agent 不需要发邀请的命令。

另一种做法（不建议）：进组时就发好邀请，再在 control-panel 里按“工作区 + DID”建索引，登录时查索引。缺点有四个：
- 加成员这一步要同步调 control-panel，还要经 NameService 解析，可能出现成员加上了、邀请没发出去的半成功状态；
- 要新增 system-config 的 key，并登记 reader；
- 工作区删除以后，记录会留下来；
- 写下的 acceptance，被邀请的人其实并没有接受过。

## 4. 实施清单

### verify-hub
- [x] D1 `LoginByRemoteVerifyHubRequest` 加可选字段 `proof_if_unknown`：有账号照旧签发；没有账号返回 `Verified`。这个请求类型是 `deny_unknown_fields`，同一个 Zone 的 control-panel 和 verify-hub 一起升级。旧调用方不带这个字段，行为不变。
- [x] D2 单元测试：带 `proof_if_unknown` 时，没有账号的 DID 也拿不到根会话，只得到 `Verified`。

### control-panel
- [x] D3 `auth.did.begin` 接受 `purpose: "workspace"` 和工作区页面地址。地址要能解析成 aiworkspace 目标，同意页上显示工作区的主机。
- [x] D4 `serve_did_callback`：purpose 是 `workspace` 时带 `proof_if_unknown`。拿到 `Verified` 后，调 aiws 的 `share.member_invite`，再走抽出来的“接受并签发”函数（从 `handle_share_session` 抽出）。返回 `not_member` 时照旧报 `resource_grant_missing`。
- [ ] D5 测试：成员 DID 的完整流程（用 mock 的 aiws），非成员，有账号的 DID 仍然走根登录。

### aiws
- [x] D6 新的服务方法 `share.member_invite {workspace_id, did}`：只许 control-panel 的服务会话调用，按 §3 第 3 步实现。
  - 调 control-panel 之前放开工作区的锁（`ws.issue_share` 也是这样：`with_ws` → `await` → `with_ws`）。
  - 同一个 DID 在几个组里时，取第一个合格的组。
- [x] D7 测试：
  - 显式成员拿到邀请；
  - 非成员和只经联系人组进来的拿不到；
  - 组带 `manage` 的拿不到；
  - 已有有效邀请时返回同一个；
  - 移出组后旧邀请失效，加回来以后再发一个新的。

### Desktop
- [x] D8 `LoginPage` / `DidLoginForm`：在工作区页面上 DID 登录时，带 purpose `workspace` 和工作区地址。成功后直接回到工作区页面，不经 Zone 根。
- [x] D9 改 `hybrid-sso-federation.spec.ts` 的预期：
  - 不带邀请、DID 是组成员时，能进来；
  - 移出后加回来，重新登录能进来，旧会话仍然失效；
  - Zone 根的 DID 登录（不是从工作区页面来的）仍然拿不到根会话。

### 文档与手册
- [x] D10 `design/control_panel/Control_Panel_Service.md` 的资源分享一节，加上“工作区成员登录”这条路。`doc/zh_CN`、`sdk/zh_CN` 里搜“定向邀请”“DID 登录”，有受影响的一起改。
- [x] D11 手册 `aiworkspace_template_dev/references/sharing.md`：其他 Zone 的人进了组，点链接用 DID 登录即可，不用发邀请。顺手删掉会被拒绝的 `entry-add --methods guest,password`（父 TODO 的 W1）。

## 5. 验收

PVE 三 Zone（ssotest，VM 300–303）：
1. alice 用 `acl.members` 把 bob 的 DID 加进一个可编辑的组，不发邀请。bob 打开工作区链接，用 bob Zone 的 DID 登录，直接进来，能改一张日卡。
2. charlie 不在组里，用同样的方式登录：被拒，提示和现在一样。
3. alice 把 bob 移出组：bob 已打开的页面在下一次请求时失效。再把 bob 加回来：bob 重新登录能进来。
4. 同一个 Zone 上 bob 在两个工作区里：从哪个工作区的页面登录，就用哪个工作区发的邀请。
5. 父 TODO §5 的第 3 步（Maya 点群里的链接直接进来）用这条路跑。

## 6. 风险

- **安全性的变化：** 以前把 DID 加进组还不够，要再发邀请才进得来；现在加进组就能进来。能加成员的人（有 `manage`）本来也能发邀请，权力没有变大，但“加了 DID、暂时不让进”这种用法没有了。这是 owner 定的。
- **只认显式成员：** 联系人组（`contact:`）和系统用户组（`group:`）是动态的，经它们进来的 DID 不会自动拿到邀请。模板和向导加的都是显式的 DID，不受影响。
- **`created_by` 必须是有 `manage` 的人：** 每次回调都会核对分享人还有没有 `manage`。邀请如果记成 Agent 的 DID，会被当成 External，核对通不过。所以记工作区 owner。
- **多个工作区（已有的情况，不是这次引入的）：** 会话的目标是整个 aiworkspace 服务，从 A 的邀请签发的会话，也能进 bob 是成员的 B；A 那边把他移出，会话就死了，哪怕他还在 B 里。Cookie 按工作区主机分开，所以实际上 bob 去 B 时会再登录一次，拿到 B 的邀请。
- **每次请求的开销（已有的情况）：** External 的每个请求都要经 verify-hub → control-panel → aiws 核对一次，没有缓存。用的人多了要看。
- **顺带发现、不在本期：**
  - 工作区“导入并替换”只复制 `share_entries`，不复制 `registered_entries` 和 `entry_acceptances`，恢复出来的工作区上旧邀请可能失效（推断）；
  - `ws.delete` 不清 control-panel 里的分享记录。

## 7. owner 的答复（12-11）

两个问题都按建议定了，没有待答的问题。

**Q1 按 §3 的做法：登录时由工作区按需发邀请，可以吗？**
和父 TODO T5 原来写的不同，原因在 §1。这个做法只给 verify-hub 加一个可选参数；system-config 没有新的数据；接受记录只在对方真的证明了 DID 以后才写。

答复：好

**Q2 被移出再加回来的人，重新登录就能进来，可以吗？**
现在的规矩是“移出再加回不恢复访问”，DV 里专门测了这一点。Q2 选 e 以后，加回组就等于重新授权，只是旧会话不会复活，要重新登录一次。

答复：可以

## 8. 实施记录（12-11）

**都没提交、没部署。**

- **verify-hub（D1、D2）：** `verify_hub_client.rs` 加了 `proof_if_unknown`；`main.rs` 在没有账号的分支返回 `Verified`。新测试 `workspace_did_login_proves_an_unknown_did_and_still_logs_in_accounts` 覆盖三种情况：没有账号的 DID 只得到 `Verified`，有账号的照旧签发，停用的账号被拒。
- **control-panel（D3、D4）：** `federation.rs` 加了 purpose `workspace` 和 `workspace_member_login`；`share_session.rs` 抽出了“接受并签发”。原有测试全过，307 个。**D5 没做：** control-panel 里没有单独用 mock aiws 跑完整流程的测试。这条路只靠 D9 的 PVE DV 覆盖，而 DV 还没跑。
- **aiws（D6、D7）：** `share.member_invite` 在 `server/src/share.rs`，README 方法表和授权表已重新生成。store 测试 `member_invitations_follow_explicit_membership` 和 server 测试 `member_invitations_are_asked_for_by_the_control_panel_only` 都过了（store `sso` 12/12，server `sso` 2/2）。
- **Desktop（D8）：** `api/sso.ts`、`DidLoginForm.tsx`、`LoginPage.tsx` 都改了：在工作区页面上用 DID 登录时，带 purpose `workspace` 和工作区地址。
- **DV（D9）：** `tests/dv/hybrid-sso-federation.spec.ts` 新增用例 “a DID a workspace group names signs in from the workspace page without an invitation”。**没跑**，要在 PVE 三 Zone 上跑。
- **文档（D10、D11）：**
  - `design/control_panel/Control_Panel_Service.md` 加了“工作区成员的 DID 登录”一段；
  - `doc/zh_CN/permission-and-privacy.md` 补了一句；
  - 手册 `references/sharing.md` 改了，`--methods guest,password` 已删掉。

  另外，`sharing.md` 里写了用 `buckyos group members <group_did>` 列群成员（新的 CLI 模块 `cli/modules/group.ts`）。
