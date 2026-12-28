# 系统配置

计划 §8.6：用户和联系人（SYS-01～SYS-10）、应用管理（SYS-20～SYS-26）。脚本在 `e2e/specs/sys.spec.ts`，公共步骤在 `e2e/lib/sys.ts`。

## 准备

**账号。** 脚本要用的普通用户、受限用户、管理员，大多由脚本自己在「用户与 Agent」里新建（用户名 `rtpu…-rtp<时间>`），只删自己建的。配置里的 user1、user2 只在 SYS-09、SYS-10 和跨 Zone 的用例里用，不改它们的密码和资料。

**样本应用。** 应用管理的用例用两个自发行的样本应用，源码在 `samples/pikg/`：

| 样本 | 目录 | 用于 |
| --- | --- | --- |
| 连连看：带脚本后端（Deno）。后端出牌、记住玩家名字和通关成绩，数据写在应用的数据目录 | `samples/pikg/lianliankan/dist/` | SYS-25、SYS-20、SYS-21、SYS-24 |
| 便签：纯前端，没有后端。内容存在浏览器里 | `samples/pikg/static-page/dist/` | SYS-26、SYS-22、SYS-23、SYS-08 |

pikg 要按每个 Zone 所有者的 DID 打包（Desktop Lite 只运行“装给谁、谁是 owner”的脚本应用），打包步骤见 SYS-25.1、SYS-26.1。打好的包放在样本目录下：

```
S-PIKG/<Zone 代号>/rtp-lianliankan-0.1.0.pikg     显示名「RTP 连连看」
S-PIKG/<Zone 代号>/rtp-note-0.1.0.pikg            显示名「RTP 便签」
```

缺包时，用到它的脚本记为 NOT_RUN。SYS-22、SYS-23、SYS-08 也可以用一个已经装好的网页应用：在 `release.env.json` 的 `extra.sys` 里写 `{"app": "<显示名>", "appMarker": "<打开后页面上一定有的一段字>"}`。

**执行顺序。** 先跑 SYS-26.1、SYS-25.1 装好样本，再跑其它应用管理的用例。`sys.spec.ts` 里已经按这个顺序排好。

## 用户和联系人

### SYS-01.1 设头像和简介，公开主页上看到的一致

- 验证：SYS-01
- 方式：脚本+人工（e2e/specs/sys.spec.ts）
- 环境：Z1
- 前置：账号 owner。脚本新建一个普通用户，用他来改资料

步骤：

1. 用这个用户登录，打开「用户与 Agent」，点自己。
2. 「头像」→「选择图片」→「从当前设备选择文件」选一张图 →「保存」。
3. 「简介」，写一句话，确定。
4. 点「预览」。
5. 在没登录的浏览器里打开他的公开主页 `https://<Zone>/homestation/<用户名>`。

检查：

- 资料页提示“资料已保存”，简介显示在名字下面。
- 「预览」打开的是他的公开主页，不是桌面。
- 公开主页上的名字、简介、头像与刚才设的一致。

证据：资料页、预览打开的页面、公开主页的截图。

当前实现：

- 「预览」打开 `/profile/<DID>`，这个地址没有页面，会被带回桌面（`src/frame/desktop/src/app/users-agents/components/detail/SelfDetailPage.tsx:129`，`src/frame/desktop/src/App.tsx` 的 `path: '*'`）。
- 公开主页（HomeStation）的简介读 HomeStation 自己的 `profile.bio`，不读「用户与 Agent」里的简介；桌面上没有设置它的界面（`src/frame/homestation/src/stream.rs` 的 `public_profile`，`src/frame/homestation/src/api.rs` 的 `profile.set` 没有调用方）。所以简介这一条现在会不一致。

### SYS-01.2 社交账号：添加、公开、隐藏、删除

- 验证：SYS-01
- 方式：人工
- 环境：Z1
- 前置：账号 user1、user2；user1 有一个 Telegram 账号（计划 §5.3）

步骤：

1. user1 打开「用户与 Agent」→ 自己 →「社交账号」→「添加」，加一个 Telegram 账号，再加一个其它平台的账号（邮箱或电话）。
2. 把 Telegram 设为公开，把另一个设为不公开。
3. 退出再登录，回到这个页面。
4. user2 打开 user1 的公开主页，再在「我的网络」里打开 user1 的名片。
5. user1 删除那个不公开的账号，退出再登录。

检查：

- 加的两个账号在重新登录后还在，公开与否和刚才设的一样。
- user2 在公开主页和名片上看得到公开的 Telegram，看不到不公开的那个。
- 删掉的账号重新登录后不再出现。

证据：每一步的截图。

当前实现：

- 只有 Telegram 会保存（`user.set_msg_tunnel`）。其它平台点「添加」只在页面里加一条占位（`new@example.com`、`+1-555-0123`），公开开关和删除也只改页面里的状态，刷新就没了（`src/frame/desktop/src/app/users-agents/datamodel/store.ts:334-354` 的 `addSocialAccount`、`toggleSocialAccountVisibility`、`updateSocialAccounts`；`components/sections/SocialAccountsSection.tsx`）。
- 公开主页（HomeStation `PublicProfileView`）不显示社交账号。

### SYS-02.1 管理员直接添加普通用户，新用户登录

- 验证：SYS-02
- 方式：脚本+人工（e2e/specs/sys.spec.ts）
- 环境：Z1、Z2
- 前置：账号 owner；最好先跑 SYS-26.1，Zone 上装着一个只给所有者用的应用

步骤：

1. owner 打开「用户与 Agent」→「添加用户」，填「本地用户名」「显示名称」「初始密码」「确认密码」，「用户类型」选普通，「下一步」，看最后一步列出的应用，「创建用户」，输入自己的密码确认。
2. 在新的浏览器里用新用户登录。
3. 打开任务栏的「所有应用」；打开「文件」。

检查：

- 新用户能登录，看到桌面。
- 「文件」里只有他自己的内容，没有所有者和别的用户的文件。
- 「所有应用」里的应用与「用户与 Agent」上他的「可用应用」一致；只给所有者用的应用不在里面。

证据：向导最后一步的文字、新用户的桌面、「文件」、「所有应用」的截图和列表。

### SYS-02.2 管理员直接添加受限用户，新用户登录

- 验证：SYS-02
- 方式：脚本+人工（e2e/specs/sys.spec.ts）
- 环境：Z1、Z2
- 前置：账号 owner

步骤：同 SYS-02.1，「用户类型」选受限。

检查：

- 新用户能登录。
- 他只看得到受限账号可以用的应用。「用户与 Agent」的说明是：受限账号自己没有应用和数据，只通过系统用户组、应用的访问范围得到。看到的应和这句话一致。
- 看不到别人的文件。

证据：登录后的界面截图、「所有应用」列表。

### SYS-03.1 用邀请链接添加用户，链接用过以后失效

- 验证：SYS-03
- 方式：脚本（e2e/specs/sys.spec.ts）
- 环境：Z2（受邀的人用 Z1 的 user1）
- 前置：Z2 的 owner；Z1 的 user1。执行：`RTP_ZONE=Z2 RTP_PEER=Z1`

步骤：

1. 受邀的人在自己 Zone 的「用户与 Agent」里点「复制 DID」，把 DID 发给 Z2 的管理员。
2. Z2 的 owner：「添加用户」→「邀请添加用户」，填「本地用户名」，「登录凭据」选 BuckyOS DID，填「收件人 DID」，「有效天数」用默认的 7，「创建邀请链接」，把链接发给对方。
3. 受邀的人在新的浏览器里打开链接，「继续」，在自己的 Zone 登录，「同意并继续」，回到邀请页，「接受邀请」。
4. 他打开 Z2 的登录页，「使用 DID 登录」，在自己的 Zone 确认。
5. 在另一个浏览器里再打开同一个链接。

检查：

- 第 3 步后页面说邀请已接受；第 4 步后看到 Z2 的桌面。
- 用过的链接再打开，页面说“此邀请已不可用”。

证据：邀请链接、邀请已接受、受邀人的桌面、用过的链接的截图。

### SYS-03.2 邀请链接过期后失效

- 验证：SYS-03
- 方式：人工
- 环境：Z2
- 前置：和静置回归（计划 §4 步骤 6）一起做

步骤：

1. 第一天：Z2 的 owner 照 SYS-03.1 的第 2 步发一个邀请，「有效天数」填 1，不打开链接。
2. 第二天，超过 24 小时后，在新的浏览器里打开这个链接。

检查：页面说邀请已不可用，不能接受，也不能借它登录。

证据：发出邀请时和第二天打开时的截图，带时间。

当前实现：有效期按天，最短 1 天，所以过期只能隔天看。

### SYS-03.3 发链接邀请一个没有 BuckyOS 的人，他自己设密码加入

- 验证：SYS-03
- 方式：脚本（e2e/specs/sys.spec.ts）
- 环境：Z1
- 前置：账号 owner。受邀的人不需要 BuckyOS，也不需要别的 Zone

步骤：

1. owner：「添加用户」→「邀请添加用户」，填「本地用户名」，「登录凭据」用默认的「用户名和密码」，「有效天数」用默认的 7，「创建邀请链接」，把链接发给对方。
2. 受邀的人在没登录过这个 Zone 的浏览器里打开链接，填「显示名称」「密码」「确认密码」，点「设置密码并登录」。
3. 他换一个浏览器，在登录页用这个用户名和刚设的密码登录。
4. 在另一个浏览器里再打开同一个链接。

检查：

- 第 1 步不要求填 DID 或邮箱；创建后提示链接只显示这一次。
- 第 2 步页面上看得到预留的用户名；提交后直接进入桌面，显示的名字是他填的显示名称。
- 第 3 步能登录。
- 用过的链接再打开，页面说账号已启用、请用用户名和密码登录，不能再设密码。

证据：邀请链接、设密码页、受邀人的桌面、用密码登录后的桌面、用过的链接的截图。

### SYS-04.1 管理员修改普通用户的密码

- 验证：SYS-04
- 方式：脚本（e2e/specs/sys.spec.ts）
- 环境：Z1
- 前置：账号 owner。改的是脚本新建的用户

步骤：

1. owner 打开「用户与 Agent」，点这个用户。
2. 找到修改密码的地方，设一个新密码，输入自己的密码确认。
3. 在新的浏览器里分别用新密码、旧密码登录这个用户。

检查：新密码能登录；旧密码登录失败，页面提示密码错误。

证据：用户详情页、旧密码登录失败的截图。

当前实现：用户详情页上没有修改密码的入口（`src/frame/desktop/src/app/users-agents/components/detail/LocalUserDetailPage.tsx`、`components/sections/AccountAdminSection.tsx`）。接口 `user.change_password` 支持管理员改别人的密码（`src/frame/desktop/src/api/user_mgr.ts:779`，`src/frame/control_panel/src/user_mgr.rs` 的 `handle_user_change_password`），但界面没有用到。现在脚本会在第 2 步失败。

### SYS-05.1 管理员删除用户：不能再登录，数据按说明处理

- 验证：SYS-05
- 方式：脚本（e2e/specs/sys.spec.ts）
- 环境：Z1
- 前置：账号 owner。删的是脚本新建的用户

步骤：

1. 新用户登录，在自己的资料里写一句简介（作为他的数据）。
2. owner 打开「用户与 Agent」，点这个用户，「移除用户」。读确认框里的说明，确认，输入自己的密码。
3. 在新的浏览器里用这个用户登录。
4. 照说明处理：owner 打开「已删除用户」，「恢复原账号」。
5. 这个用户再登录，看自己的资料。

检查：

- 第 3 步登录失败。
- 删除时界面说明了数据怎么处理（当前的说明：账号标记为已删除，保留原身份和数据，管理员可以恢复原账号）。
- 照说明恢复后，他能登录，原来的简介还在。

证据：确认框的文字、删除后的用户列表、登录失败的提示、恢复后的资料页。

### SYS-05.2 不能删除自己和 Zone 的所有者

- 验证：SYS-05
- 方式：脚本（e2e/specs/sys.spec.ts）
- 环境：Z1
- 前置：账号 owner。脚本新建一个用户，改成管理员；结束时删掉它

步骤：

1. owner 打开「用户与 Agent」，点自己。
2. 新的管理员登录，打开「用户与 Agent」，点所有者；再点自己。

检查：

- 自己的资料页上没有「移除用户」。
- 别的管理员打开所有者时，没有「移除用户」，或者点了以后被拒绝。脚本只看按钮在不在，不点确认，免得真把所有者删掉；按钮在的话，由人在测试 Zone 上点一次，看是不是被拒绝。

证据：两个页面的截图。

当前实现：所有者登录用的账号是一个普通的管理员记录（`src/kernel/scheduler/src/system_config_builder.rs` 的 `add_default_accounts`：`users/root` 之外另建 `users/<所有者>`，类型 Admin）。删除时后端只拒绝 `root` 和自己（`src/frame/control_panel/src/user_mgr.rs` 的 `save_user_state`），界面也没有区分所有者（`LocalUserDetailPage.tsx` 的 `handleRemove` 只看是否管理员）。别的管理员看来可以删除所有者的登录账号，要确认。

### SYS-06.1 修改自己的密码

- 验证：SYS-06
- 方式：脚本（e2e/specs/sys.spec.ts）
- 环境：Z1
- 前置：账号 owner。改的是脚本新建的用户自己的密码，不动所有者的密码

步骤：

1. 用户登录，打开「用户与 Agent」，点自己，在「安全与账号」的「密码」一行点「修改」。
2. 填当前密码和新密码，确认。
3. 在新的浏览器里分别用新密码、旧密码登录。

检查：新密码能登录；旧密码登录失败。

证据：修改密码的界面、旧密码登录失败的截图。

当前实现：「修改」打开修改密码的对话框，当前密码换一次 sudo 会话，新密码填两次（`src/frame/desktop/src/app/users-agents/components/sections/SecuritySection.tsx` 的 `ChangePasswordDialog`）。「两步验证」「上次登录」已经去掉。

### SYS-07.1 登录页的「忘记密码？」给出找回的指引

- 验证：SYS-07
- 方式：脚本（e2e/specs/sys.spec.ts）
- 环境：Z1

步骤：在没登录的浏览器里打开 Zone，点「忘记密码？」。

检查：

- 不跳页、不弹角落提示，表单下方就地展开说明，再点一次收起。
- 说明分三种人：Zone 是自己的，打开 BuckyOS App →「设置」→「管理 Zone」→ 选这个 Zone →「重设密码」；App 的密码也忘了，先在 App 里用助记词「导入账户」设新密码；Zone 的其他成员，请管理员重设。

证据：点了以后的截图。

当前实现：`src/frame/desktop/src/auth/LoginPage.tsx` 的 `showForgotHelp`，三段文字是 `sso.login.forgot.*`。

### SYS-07.2 忘了密码，重新进入自己的 Zone

- 验证：SYS-07
- 方式：人工
- 环境：Z1
- 前置：
  - 所有者：用 BuckyOS App 激活的测试 Zone，App 里有这个身份，手上有它的助记词；Zone 上存过文件和聊天。
  - 其他成员：同一个 Zone 上新建、存过文件和聊天的用户，以及一个管理员。

步骤：

1. 所有者：在没登录的浏览器里点「忘记密码？」，照界面的指引一步步做，不看别的文档：在 App 里对这个 Zone 点「重设密码」，输入 App 的密码。
2. 所有者，App 的密码也忘了：在 App 里用助记词「导入账户」，设一个新密码（不用删除身份、不用重装），再做第 1 步。
3. 其他成员：管理员在「用户与 Agent」里打开这个成员，点「重设密码」，输入自己的密码和新密码两遍；把新密码告诉成员。
4. 各自用新密码登录，打开「文件」、MessageHub。

检查：

- 只靠界面指引重设了密码；登录后文件、聊天记录都在。
- 所有者在第 1、2 步之后，Zone 的密码就是 App 的密码；下次用 App 激活别的设备时，SN 的密码也跟着换成它。
- 别的管理员打开所有者时，没有「重设密码」。

证据：全程截图。

当前实现：App 用身份私钥签一份一次性的 sudo 声明，经 verify-hub 的 `sudo_by_jwt` 换 sudo 会话，再调 control-panel 的 `user.change_password`；改所有者的密码只认所有者自己（`src/frame/control_panel/src/user_mgr.rs` 的 `password_change_allowed`）。设计见 `notepads/forgot-password-owner-key-reset-todo.md`。

### SYS-08.1 用户组：按组授权应用，成员变动后权限跟着变

- 验证：SYS-08、SYS-23
- 方式：脚本（e2e/specs/sys.spec.ts）
- 环境：Z2
- 前置：账号 owner；先跑 SYS-26.1（或 `extra.sys.app`）。脚本新建两个用户 A、B 和一个组

步骤：

1. owner 打开「用户与 Agent」→「系统用户组」，填「组 ID」「名称」，「新建用户组」；在这个组的「添加成员…」里选 A。
2. 打开「应用服务」→ 便签的详情页，「访问范围」选「指定的人或组」，「添加人或组…」选这个组。
3. A、B 各自登录，打开便签的地址。
4. 把 A 移出组（成员名片上的 ×），把 B 加进组。A、B 重新登录，再打开。
5. 「重命名」这个组，B 再打开。
6. 「删除」这个组，B 再打开。
7. 把便签的访问范围改回原来的。

检查：

- 第 3 步：组里的 A 能打开，组外的 B 打不开。
- 第 4 步：A 打不开了，B 能打开。
- 第 5 步：改名不影响，B 仍能打开。
- 第 6 步：组删了，B 打不开。

证据：组和成员、访问范围、各次打开结果的截图。

### SYS-08.2 按组授权文件夹

- 验证：SYS-08
- 方式：人工
- 环境：Z2
- 前置：SYS-08.1 的组和用户 A、B（或另建）

步骤：

1. owner 在「文件」里建一个文件夹，放一个文件；右键「文件夹权限…」，把这个组加进去，给读权限。
2. A（在组里）、B（不在组里）各自打开这个文件夹。
3. 把 A 移出组，把 B 加进组，各自重新登录再打开。

检查：组里的人能打开，组外的人不能；成员变动后跟着变。

证据：权限对话框和各次打开结果的截图。

当前实现：「文件夹权限」里只能选用户、「所有 Zone 用户」和「公开」，不能选用户组（`src/frame/desktop/src/app/filebrowser/dialogs/PermissionsDialog.tsx:53-56` 的候选列表；输入的文字只会当成 `user:<id>`）。这一项现在做不了。

### SYS-09.1 用户组的成员里能选联系人组

- 验证：SYS-09
- 方式：脚本（e2e/specs/sys.spec.ts）
- 环境：Z1
- 前置：账号 owner、user1

步骤：

1. owner 打开「我的网络」，「新建分组」，起名，「选择成员」选 user1，「创建分组」。
2. 打开「用户与 Agent」→「系统用户组」，新建一个组，打开它的「添加成员…」。

检查：「添加成员…」里能选到刚建的联系人组。

证据：联系人组、「添加成员…」选项的截图和列表。

当前实现：用户组的成员只能是本 Zone 的账号。界面只列账号（`src/frame/desktop/src/app/users-agents/components/groups/UserGroupsPage.tsx` 的 `GroupCard`），后端也只收用户 ID（`src/frame/control_panel/src/user_group_mgr.rs:299` 的 `handle_user_group_set_members`）。现有的「通讯录投影」方向相反：把用户组的成员投影到通讯录里，不是把联系人组加进用户组。

### SYS-09.2 联系人组投影到用户组，含其它 Zone 的好友

- 验证：SYS-09
- 方式：人工
- 环境：Z1→Z2、Z2→Z1（箭头前是好友所在的 Zone，箭头后是建用户组的 Zone）
- 前置：两个 Zone 的 owner 互为好友；Z2 上装着便签（SYS-26.1）

步骤：

1. Z2 的 owner 在「我的网络」里建一个联系人组，放进 Z1 的 owner 和 Z2 的 user1。
2. 把这个联系人组加进一个用户组，把便签的访问范围设为这个用户组。
3. Z1 的 owner 用 DID 登录 Z2，打开便签；Z2 的 user1 打开便签；Z2 的 user2 打开便签。
4. 把 user1 移出联系人组、把 user2 加进去，再各自打开。
5. 把联系人组移出用户组，再各自打开。

检查：

- 第 3 步：联系人组里的人（包括 Z1 的 owner）能打开，user2 不能。
- 第 4 步：跟着联系人组的变动变。
- 第 5 步：都打不开了。

证据：每一步的截图。

当前实现：同 SYS-09.1，第 2 步就做不了。

### SYS-10.1 联系人：添加、分组、解除好友、删除，各处一致

- 验证：SYS-10
- 方式：脚本+人工（e2e/specs/sys.spec.ts）
- 环境：Z1
- 前置：账号 owner。脚本新建两个用户 A、B

步骤：

1. B 在「用户与 Agent」里复制自己的 DID 给 A。A 打开「我的网络」→「加好友」，填 B 的 DID，「查看」，「加好友」。B 在「请求」里接受。
2. A「新建分组」，起名，选 B，「创建分组」。
3. A 在 MessageHub「发起聊天」里找 B，进入会话。
4. A 在「我的网络」里找导入联系人的入口。
5. A 在分组里点开 B，「移出分组」。
6. A 在「好友」里点开 B，「解除好友」（勾上“我明白”），再「删除联系人」。
7. B 打开「我的网络」→「好友」。

检查：

- 第 1、2 步后，A 的「好友」和分组里都有 B；第 3 步在 MessageHub 里找得到 B。
- 第 4 步有「导入」入口。
- 第 5 步后分组里没有 B；第 6 步后 A 的好友里没有 B，B 的好友里也没有 A。
- MessageHub 的联系人、会话列表、发起聊天里对 B 的显示和「我的网络」一致（人看截图）。

证据：每一步的截图。

当前实现：「我的网络」没有导入联系人的界面。后端有 `contact.import_contacts`，来源标签“导入”（`manual_import`）也有，但没有入口（`src/frame/msg_center`；`src/frame/desktop/src/app/my-network/`）。第 4 步会记为失败，其余照常往下做。

### SYS-10.2 导入联系人

- 验证：SYS-10
- 方式：人工
- 环境：Z1
- 前置：一份从手机或邮箱导出的通讯录（vCard 或 CSV，10 个人以上，英文名为主，有几个中文名和日文名）

步骤：在「我的网络」里导入这份通讯录；打开 MessageHub「发起聊天」，搜其中一个人；再按中文名、日文名各搜一个。

检查：导入的人出现在「我的网络」里，来源是“导入”；MessageHub 里找得到。

证据：导入前后的截图。

当前实现：同 SYS-10.1，没有导入入口。

## 应用管理

### SYS-26.1 把纯前端应用做成自发行的 pikg 并安装

- 验证：SYS-26
- 方式：脚本+人工（e2e/specs/sys.spec.ts）。第 1～4 步人工打包，第 5 步起脚本
- 环境：Z1、Z2
- 前置：测试者的电脑上有 Node.js；账号 owner；owner 的 DID（「用户与 Agent」→ 自己 →「复制 DID」）

步骤：

1. 把 `samples/pikg/static-page/` 复制到一个空目录，进入它。
2. `npx buckyos --non-interactive pikg init . --name rtp-note --owner <owner 的 DID> --kind static-web --source ./dist`
3. 在 `dapp_meta/app.json` 里把 `show_name` 改成 `RTP 便签`。
4. `npx buckyos pikg doctor dapp_meta`，`npx buckyos pikg build dapp_meta`，`npx buckyos pikg pack dapp_dist`，`npx buckyos pikg info dapp_dist/rtp-note-0.1.0.pikg`；签名见 SYS-25.1 第 6 步。把包放到样本目录 `S-PIKG/<Zone 代号>/`。
5. owner 打开「应用服务」→「添加应用」→「选择安装包」→「从当前设备选择文件」，选这个包。
6. 看安装对话框的第一屏，「查看安装计划」，「确认并安装」，输入密码授权，等到「打开应用」。
7. 在应用详情页的「运行信息」里找到地址，打开；写几个字，刷新。

检查：

- 第 2～4 步命令都成功，`info` 的输出里有签名人（签过名的话）。
- 安装前看得到：「来源」是“本机”，「签名人」是签名用的 DID 或“没有签名”，「安全等级」「风险等级」，「声明的权限」（这个包没有要权限，写着“不要求任何权限”）。
- 装完得到一个地址，页面能打开，写的字刷新后还在。

证据：命令输出、安装前的说明、安装完成、页面的截图。

当前实现：`pikg init` 要从 owner 的 DID 推出 App 的 DID，只认 `did:bns:` 开头的 DID（websdk `doc/modules/pikg.md` 的 init 一节）。用自有域名的 Zone（Z2）上 owner 的 DID 如果不是这种形式，第 2 步会失败，要记下报错。

### SYS-25.1 把带脚本后端的连连看做成自发行的 pikg 并安装

- 验证：SYS-25
- 方式：脚本+人工（e2e/specs/sys.spec.ts）。第 1～6 步人工打包，第 7 步起脚本
- 环境：Z1、Z2
- 前置：同 SYS-26.1；想在本机试跑时另装 Deno

步骤：

1. 把 `samples/pikg/lianliankan/` 复制到一个空目录，进入它。可以先在本机试跑：`cd dist && BUCKYOS_SERVICE_PORT=38517 deno run --allow-net --allow-env --allow-read --allow-write main.ts`，浏览器打开 `http://127.0.0.1:38517/`。
2. `npx buckyos --non-interactive pikg init . --name rtp-lianliankan --owner <owner 的 DID> --kind script --source ./dist`
3. 在 `dapp_meta/app.json` 里：`show_name` 改成 `RTP 连连看`；`permissions` 改成 `[{"scope_path": "msg-center/notify", "required": false, "actions": ["write"], "exp": null}]`；`service_config_tips` 改成：

   ```json
   {
     "service_endpoints": {
       "www": {
         "protocol": "http",
         "inner_port": 3000,
         "required": true,
         "expose": { "route": { "type": "web" }, "scope": "", "allow_guest": false }
       }
     }
   }
   ```

4. `npx buckyos pikg doctor dapp_meta`，`npx buckyos pikg build dapp_meta`，`npx buckyos pikg pack dapp_dist`，`npx buckyos pikg info dapp_dist/rtp-lianliankan-0.1.0.pikg`。
5. 记下 `info` 输出里的权限和签名状态。
6. 签名：本机有 owner 的身份（`~/.buckyos` 下有 `authentication.private.pem`）时 `npx buckyos pikg sign dapp_dist/rtp-lianliankan-0.1.0.pikg`；没有时用一把测试用的发布者私钥 `--key <pem> --did <did>`，或者不签。记下用了哪种。把包放到样本目录 `S-PIKG/<Zone 代号>/`。
7. 照 SYS-26.1 的第 5、6 步安装。
8. 打开应用的地址：看牌面出来，填「玩家名字」「保存名字」，刷新；玩一局到通关。

检查：

- 安装前看得到：「来源」“本机”；「签名人」是第 6 步签名的 DID（不签时是“没有签名”）；「安全等级」与签名方式相符（owner 签的是“本 Zone 签名”，测试发布者签的是“陌生签名人”，不签是“无签名（开发）”）；「风险等级」；「声明的权限」里有“给你发通知 · 可选”；「它能做什么」里列出“会在你的设备上运行它自己的程序”。
- 装完得到一个地址。前端：牌面出来，能点掉成对的牌。后端：页面上写着“后端正常”；名字刷新后还在；通关后成绩出现在“最好成绩”里。

证据：命令输出、安装前的说明、安装完成、连连看页面的截图。

当前实现：

- Desktop Lite（Z1）上自己的脚本应用只用节点自带的 Deno 跑，入口必须是 ts/js，Python 入口会被拒绝（`src/kernel/node_daemon/src/app_loader.rs` 的 `own_script_entry`）；还要求包的 owner 就是安装它的用户。仓库里现有的脚本样本 `test/app_installer_test/pikg_samples/script-host` 是 Python 写的，在 Z1 上跑不起来，所以另做了这个 Deno 的连连看。
- 只存在 BuckyOS App 钱包里的私钥不能给包签名（websdk `doc/modules/pikg.md` §6.1）。用 App 激活的 Zone，owner 多半只能不签，或者交给自己的 Agent 用 `--as-agent` 签。

### SYS-20.1 停止应用：谁都打不开，数据保留；重新启动后恢复

- 验证：SYS-20
- 方式：脚本+人工（e2e/specs/sys.spec.ts）
- 环境：Z1
- 前置：先跑 SYS-25.1

步骤：

1. owner 打开连连看，填一个玩家名字，保存。
2. 「应用服务」→ 连连看的详情页，「停止」，等状态变成“未启动”。
3. owner 自己打开连连看的地址；在没登录的浏览器里也打开。
4. 回到详情页，「启动」，等状态变成“运行正常”，再打开。

检查：

- 第 3 步谁都打不开（错误页或说明应用没运行，不是连连看）。
- 第 4 步能打开，第 1 步的名字还在。

证据：停止后的详情页、停止时打开的结果、重新启动后的页面截图。

### SYS-20.2 停止的应用重启电脑后仍是停止

- 验证：SYS-20
- 方式：人工
- 环境：Z1
- 前置：SYS-20.1 做完

步骤：

1. 在连连看的详情页「停止」。
2. 重启 Zone 所在的电脑，等 Zone 恢复，登录。
3. 打开连连看的详情页和地址。「启动」，再打开。

检查：重启后它仍是“未启动”，地址打不开；启动后能打开，名字还在。

证据：重启前后的截图，带时间。

### SYS-21.1 删除应用并保留数据，重装后数据还在

- 验证：SYS-21
- 方式：脚本（e2e/specs/sys.spec.ts）
- 环境：Z1
- 前置：先跑 SYS-25.1；样本 `S-PIKG/<Zone 代号>/rtp-lianliankan-0.1.0.pikg`

步骤：

1. owner 打开连连看，填一个玩家名字，保存。
2. 详情页「卸载…」，选「保留数据」，「卸载」，输入密码。
3. 打开连连看的地址。
4. 照 SYS-26.1 第 5、6 步重装同一个包，打开地址。

检查：

- 卸载时能选保留或删除数据。
- 第 3 步地址打不开。
- 第 4 步名字还在。

证据：卸载对话框、卸载后打开的结果、重装后的页面截图。

### SYS-21.2 删除应用并删除数据，重装后是空的

- 验证：SYS-21
- 方式：脚本（e2e/specs/sys.spec.ts）
- 环境：Z1
- 前置：同 SYS-21.1

步骤：同 SYS-21.1，第 2 步选「删除数据」。

检查：地址打不开；重装后玩家名字是“未设置”。

证据：重装后的页面截图。

### SYS-22.1 设为公开：没登录的人能打开，改回去以后不能

- 验证：SYS-22
- 方式：脚本（e2e/specs/sys.spec.ts）
- 环境：Z1
- 前置：先跑 SYS-26.1（或 `extra.sys.app`）

步骤：

1. 「应用服务」→ 便签的详情页，「访问范围」选「只有我」；在没登录的浏览器里打开它的地址。
2. 「访问范围」选「所有人含访客」，没登录的浏览器再打开。
3. 改回「只有我」，没登录的浏览器再打开。
4. 把访问范围改回原来的。

检查：第 1、3 步打不开（被带到登录页）；第 2 步能打开。

证据：三次打开结果的截图。

### SYS-23.1 指定可见的用户：只有他看得到、打得开

- 验证：SYS-23
- 方式：脚本（e2e/specs/sys.spec.ts）
- 环境：Z2
- 前置：先跑 SYS-26.1（或 `extra.sys.app`）。脚本新建用户 A、B

步骤：

1. 便签的详情页，「访问范围」选「指定的人或组」，「添加人或组…」选 A。
2. A、B 各自登录，看「所有应用」，打开便签的地址。
3. 把 A 从列表里移除，A 重新登录再打开。
4. 把访问范围改回原来的。

检查：

- A 的「所有应用」里有便签，能打开；B 的「所有应用」里没有，打不开。
- 移除后 A 打不开。
- 按组指定的情况在 SYS-08.1 里检查。

证据：访问范围、A 和 B 的「所有应用」、打开结果的截图。

### SYS-24.1 去掉一项可选权限，装好以后再改；升级多要的权限要确认

- 验证：SYS-24
- 方式：人工
- 环境：Z1
- 前置：SYS-25.1 打包用的目录；连连看还没装（装过的先「卸载…」「删除数据」）

步骤：

1. 照 SYS-25.1 第 7 步安装，在安装计划的「权限」里去掉“给你发通知 · 可选”，再「确认并安装」。
2. 打开连连看，玩到通关。
3. 详情页「安装设置」→「修改…」，在「修改安装选项」里把“给你发通知”勾上，确认；再玩到通关。
4. 在打包目录里把 `app.json` 的 `version` 改成 `0.2.0`，`permissions` 再加一项 `{"scope_path": "zone/library", "required": false, "actions": ["read"], "exp": null}`，重新 build、pack（签名同上）。
5. 照 SYS-26.1 第 5 步，在「应用服务」→「添加应用」里选 0.2.0 的包。

检查：

- 安装计划里可选权限可以去掉，必需的不能。
- 第 1 步后，「修改安装选项」里“给你发通知”是没勾的；第 3 步后是勾上的。
- 第 5 步：安装器把它当作升级，列出新版本多要的权限，要用户确认后才升级；不确认就停在 0.1.0。
- 应用只能做被授予的事：看第 2、3 步有没有收到通关通知。

证据：安装计划、修改安装选项、升级时的确认界面截图。

当前实现：样本的连连看不调用通知接口，“只能做被授予的事”这一条看不出差别。要么给连连看加一个通关时发通知的功能（需要把 BuckyOS SDK 打进包里，见 `sdk/app-script-host.md` 的“Bundle dependencies”），要么另找一个会发通知的应用来做第 2、3 步。从发布源升级时，详情页的「检查更新」会列出“新版本还需要这些权限”（`app-service-upgrade-state` 的 `PERMISSION_RECONFIRM_REQUIRED`）；自发行的包没有发布源，只能像第 5 步这样选新包，确认界面以安装器里看到的为准。
