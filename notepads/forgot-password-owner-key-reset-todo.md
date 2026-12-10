# 忘记密码：用助记词（owner 私钥）重设密码 TODO

状态：2026-12-09 立项，未实施。同日 owner 裁决了 Q1–Q10（§8）：Q3 不采纳建议，SN 密码只在激活时同步，原 W5 删除；Q1 补充了在删除账号的对话框里做引导；其余按建议。§3、§4 已按裁决改写，可以开工。

源码基线：buckyos `c98365a40`、BuckyOSApp `7371309`、cyfs-gateway `f17e06e4`、sn-business `23b8f38`、buckyos-websdk `4115aa4`。

涉及仓库：

| 仓库 | 改什么 |
| --- | --- |
| cyfs-gateway（`src/components/cyfs-sn`） | SN 新方法：用 owner 签名登录，同时可以换 SN 密码；AuthDB 加“改密码凭证” |
| sn-business（`src/apps/sn_auth_db`） | AuthDB provider（Postgres）实现同一个新方法 |
| buckyos-websdk | `SnClient` 加新方法 |
| buckyos | verify-hub 用 owner 签名换 sudo；Desktop 登录页“忘记密码？”；node_active 激活改用 owner 签名登录 SN；node_daemon 给网页恢复路径签名 |
| BuckyOSApp | 用助记词覆盖导入（换钱包密码）；Zone 详情“重设密码”；各个密码框的“忘记密码？” |

## 0. owner 的思路（12-09 原文要点）

- 登录界面的“忘记密码”点了没反应。
- 用户按推荐流程在 BuckyOS App（技术上是钱包）里创建账号；忘记密码后用助记词恢复、设新密码，但这个账号无法激活 Zone（提示密码错误）。根本原因：首次创建账号时的密码也是 SN 的密码。
- 解决思路：**用户密钥最大**，只要还有助记词，就能重设所有密码。
- 通过钱包激活的流程里，SN 应该优先认用户私钥签名的请求，并且顺便重设密码。
- 钱包删除账号也要输入密码，而这时密码已经忘了：提示用户走“App 重新安装 → 导入助记词”。
- 对自己是 owner 的 Zone，钱包可以重设密码（会触发签名）。页面上的“忘记密码”按钮提示用户用钱包完成操作。

## 1. 问题在哪

一个密码有三份副本，都在钱包创建账号时写定。之后只有钱包本地那一份能换（用助记词导入时设新密码），另外两份没有任何修改入口：

| 副本 | 存在哪 | 现在谁能改 |
| --- | --- | --- |
| 钱包本地密码 | 用 PBKDF2 派生 AES-256-GCM 密钥，加密助记词（[crypto.rs](../../BuckyOSApp/src-tauri/src/did/crypto.rs)）；不存密码哈希，能解开就算密码对 | 导入助记词时设新的；但同一身份已在本机时导入被拒（§2.1） |
| SN 账号密码 | `user_auth` 表：PBKDF2(`pwd_hash`)，带随机盐（[sn_auth_manager.rs:102-136](../../cyfs-gateway/src/components/cyfs-sn/src/sn_auth_manager.rs#L102-L136)） | 没有任何方法：SN 只有 `check_username / check_active_code / register / login / refresh / logout / me` |
| 每个 Zone 的 owner 账号密码 | system-config `users/<owner>/settings` 的 `password`（[system_config_builder.rs:219-251](../src/kernel/scheduler/src/system_config_builder.rs#L219-L251)） | `user.change_password` 要 sudo 会话，而 sudo 只能用旧密码换（§2.4） |

三处共用同一个摘要：`pwd_hash = Base64(SHA256(password + username + ".buckyos"))`（[account.ts:58-70](../../buckyos-websdk/src/account.ts#L58-L70)；钱包里是 [session.rs:73-75](../../BuckyOSApp/src-tauri/src/zone/session.rs#L73-L75) 的 `password_digest`）。

owner 私钥（由助记词派生）是三处都认得的、更高的身份：SN 能从 BNS 读到 OwnerDocument 里的公钥，Zone 的 ZoneDocument 里也有。但 SN 和 Zone 都没有“用 owner 签名改密码”的入口，所以用户手里有助记词也进不去。

用户看到的三个症状：

1. **Desktop 登录页的“忘记密码？”没反应**：`onClick` 里只有 `// TODO: navigate to forgot-password flow`（[LoginPage.tsx:460-471](../src/frame/desktop/src/auth/LoginPage.tsx#L460-L471)）。
2. **用助记词导入、设了新密码以后激活 Zone，报“用户名或密码不对”**：
   1. 钱包导入只用新密码重新加密助记词，不联系 SN（[useDidFlow.ts:333-380](../../BuckyOSApp/src/features/did/useDidFlow.ts#L333-L380)）。
   2. 激活页请钱包签名时，钱包返回 `pwd_hash = digest(新密码)`（[bridge.rs:115-140](../../BuckyOSApp/src-tauri/src/did/bridge.rs#L115-L140)）。
   3. 激活页用它做 SN `auth.login`（[active_lib.ts:447-458](../src/kernel/node_active/active_lib.ts#L447-L458)）。
   4. SN 里存的还是旧密码，返回 `[SN:1005:invalid_password]`，node_active 显示 `sn_error_invalid_password`。
   - 同时，导入前激活的那些 Zone 也拒绝钱包保存的新凭证：钱包把它们标成 `need_password`，用户只能输入旧密码。
3. **忘了钱包密码就是死路**：删除、切换、备份身份都先用密码解开助记词（[Setting.tsx:201-275](../../BuckyOSApp/src/pages/main/Setting.tsx#L201-L275)、[IdentityList.tsx:49-79](../../BuckyOSApp/src/pages/main/IdentityList.tsx#L49-L79)）；用助记词再导入同一个身份又会被 `IdentityExists` 拒绝（[commands.rs:365-383](../../BuckyOSApp/src-tauri/src/did/commands.rs#L365-L383)）。

## 2. 现状（按基线核对）

### 2.1 钱包（BuckyOSApp）

- **创建**：Welcome → `/create` → 助记词 → `/bind-sn`。`/bind-sn` 收 SN 用户名、邮箱、密码（至少 6 位）、激活码。先用 `hashPassword(name, password)` 调 SN `auth.register`，成功后才在本地加密保存（[useDidFlow.ts:186-288](../../BuckyOSApp/src/features/did/useDidFlow.ts#L186-L288)）。`auth.register` 返回的 SN token 被丢掉，钱包不保存任何 SN 会话。
- **`remember_password`**：把 `password_digest(sn_username, 密码)` 存进系统钥匙串的 `wallet:<账号>`，作为登录 owner Zone 的凭证（[zone/mod.rs:266-279](../../BuckyOSApp/src-tauri/src/zone/mod.rs#L266-L279)）。导入、查看助记词、每次签名后都会重写，所以它总是跟着当前钱包密码。
- **导入**：只问助记词和密码（界面上叫“本地密码”）。通过 BNS 的 `queryNamesByAddress` 找到身份，不调用 SN（[ImportDid.tsx](../../BuckyOSApp/src/pages/did/ImportDid.tsx)、[bns_client.ts:136-155](../../BuckyOSApp/src/services/bns_client.ts#L136-L155)）。同一 owner DID 或同名身份已在本机时直接拒绝。
- **删除**：先确认，再输入密码；用 AES-GCM 解密来验证密码，然后 `delete_wallet` → `zone::forget_account`。不碰 SN 和 BNS（[commands.rs:619-654](../../BuckyOSApp/src-tauri/src/did/commands.rs#L619-L654)）。
- **激活**：钱包打开设备自己的激活页（`act_*` 窗口或手机原生视图）。激活页只能调用 `getPublicKey / getCurrentUser / resolve_did / openExternalUrl / signJsonWithActiveDid`（[bridge.rs:156-181](../../BuckyOSApp/src-tauri/src/content/bridge.rs#L156-L181)）。`signJsonWithActiveDid` 弹原生密码框，用 owner 私钥把每个 payload 签成 EdDSA JWT；只有激活页额外拿到 `pwd_hash`。
- **登录 Zone**：只用密码摘要，走 verify-hub `login_by_password`（[session.rs:295-314](../../BuckyOSApp/src-tauri/src/zone/session.rs#L295-L314)）。钱包从不用 owner 签名登录 Zone。
- **Zone 详情**（[ZoneDetail.tsx](../../BuckyOSApp/src/pages/main/ZoneDetail.tsx)）：重新登录（`SignInDialog`，[SignInDialog.tsx:23-40](../../BuckyOSApp/src/features/zone/SignInDialog.tsx#L23-L40)）、重连、退出、从列表移除，以及 owner Zone 才有的“解绑”（[ZoneDetail.tsx:162-171](../../BuckyOSApp/src/pages/main/ZoneDetail.tsx#L162-L171)）。没有改密码。
- **可照抄的模板——解绑**：解绑是现成的“owner 签名授权一次 SN 操作”。[unbindZone.ts:19-66](../../BuckyOSApp/src/features/did/unbindZone.ts#L19-L66) 构造 claims，用 `signJsonWithActiveDid(password, [claims], ownerAuthenticationKeyId(doc))` 签名，调 SN `owner.remove_bound_zone`。
- **有 i18n 的语言**：9 种，`src/i18n/translations/{en,zh,zhTW,ja,ko,de,fr,es,ru}.ts`。

### 2.2 SN（cyfs-sn + sn-business）

- **`auth.login {name, pwd_hash}`**：要求账号是 Active，用 PBKDF2 校验；签发 access（1 小时）和 refresh（24 小时）token，记入 `account_sessions`（[api/auth.rs:299-336](../../cyfs-gateway/src/components/cyfs-sn/src/api/auth.rs#L299-L336)）。没有限流。
- **SN 库里不存 owner 公钥**：普通注册的 `users.public_key` 是空的。权威公钥从 BNS 读：`resolve_owner_document_snapshot`（[sn_bns_proxy.rs:918-922](../../cyfs-gateway/src/components/cyfs-sn/src/sn_bns_proxy.rs#L918-L922)）。
- **现成的 owner 签名校验**：`verify_remove_bound_zone_authorization` 与 `owner_authentication_keys`（[sn_bns_proxy.rs:1054-1202](../../cyfs-gateway/src/components/cyfs-sn/src/sn_bns_proxy.rs#L1054-L1202)）：
  - OwnerDocument 的 `id` 必须是 `did:bns:<name>`；只用 `authentication` 里列出、且和 `kid` 对得上的 key。
  - 只接受 EdDSA；`aud` 固定，必须有 `sub / aud / iat / exp`。
  - `exp - iat <= 300`，`iat <= now + 30`；`operation` 和各参数逐项比对。
  - 防重放靠 CAS 加 `request_id`，**没有 jti 存储**。
- **AuthDB 两套实现**：cyfs-sn 内的 SQLite 和远程 sn-business Postgres，契约与 schema 都是 3（[sn_auth.rs:27-28](../../cyfs-gateway/src/components/cyfs-sn/src/sn_auth.rs#L27-L28)）。SN 启动时要求 provider **严格同版**（[sn_server.rs:2749-2765](../../cyfs-gateway/src/components/cyfs-sn/src/sn_server.rs#L2749-L2765)）。凭证只有插入（注册时）和更新 `last_login_at`，没有改密码的方法。
- **两个可复用的部件**：`revoke_user_sessions`（吊销某用户的全部 session）；按用户名加锁的 `async_named_locker`（[api/auth.rs:143-150](../../cyfs-gateway/src/components/cyfs-sn/src/api/auth.rs#L143-L150)）。
- **sn-user-api** 的 `POST /api/user/login` 读同一行 `user_auth`。node_daemon 激活时用它设中转区域（[sn_relay.rs:145-185](../src/kernel/node_daemon/src/sn_relay.rs#L145-L185)），失败不致命。
- **文档**：[SN-Auth.md](../../cyfs-gateway/doc/SN/SN-Auth.md) 第 29-38 行要求“账号恢复、密码找回……不能绕过 BNS owner key”。第 290-301 行规划了按邮箱找回（一次性凭证、吊销 session，禁止只凭 username + email 重置），尚未实现。owner 签名改 SN 密码与这两条不冲突：它比邮箱更强，方向是从 owner key 往下。

### 2.3 激活页（node_active）

- **钱包路径**（`signWalletDocuments`，[active_lib.ts:570-608](../src/kernel/node_active/active_lib.ts#L570-L608)）：
  - 第一次 `walletSign` 签 Boot / DeviceMini / Device 三份文档，必须带回 `pwd_hash`。
  - 第二次签 ZoneDocument。
  - `adminPasswordHash` 就是钱包的 `pwd_hash`。
- **`activateNode`**（[active_lib.ts:635-696](../src/kernel/node_active/active_lib.ts#L635-L696)）：
  - 先 `acquireSnAccessToken`：先试 refresh，再用 `pwd_hash` 做 `auth.login`。
  - 再 `commit_active`，`system_settings.admin_password_hash` 用同一个值。
  - `memo` 保存已签好的文档，commit 失败后重试时不再找钱包。
- **域名步骤** `authorizeWalletDomainSession`（[active_lib.ts:488-511](../src/kernel/node_active/active_lib.ts#L488-L511)）：签一个 `buckyos.node_active.domain_bind` payload，但这个签名谁也不校验，只是为了拿 `pwd_hash` 去 `auth.login`。
- **网页路径的“我已注册”**（`restoreWebOwner`，[active_lib.ts:204-224](../src/kernel/node_active/active_lib.ts#L204-L224)，界面在 [RestoreIdentity.tsx](../src/kernel/node_active/src/components/steps/RestoreIdentity.tsx)）：先用密码登录 SN，再检查助记词和 BNS 上的 owner key 是否一致。忘了密码，这条路同样走不通。
- **助记词签名**：node_daemon 已能用助记词派生 owner 私钥签文档（`owner_signing_key` / `sign_web_active_documents`，[active_server.rs:1138-1162](../src/kernel/node_daemon/src/active_server.rs#L1138-L1162)）。

### 2.4 Zone（verify-hub / control-panel / Desktop）

- **密码存在哪**：激活时 `admin_password_hash` 写进 `security/start_config.json`，scheduler 只在首次启动时读它。之后的真相源是 `users/<owner>/settings.password`。`users/root/settings` 也写了同一个值，但 root 不能登录（`reject_root_session_subject`），重设时不用管它。
- **密码登录**：verify-hub `validate_password_login` 比较 `SHA256(settings.password + nonce)`（[verify_hub main.rs:1075-1148](../src/kernel/verify_hub/src/main.rs#L1075-L1148)）。
- **改密码**：`user.change_password {user_id?, new_password_hash}`（[user_mgr.rs:2135-2188](../src/frame/control_panel/src/user_mgr.rs#L2135-L2188)），权限检查在 `password_change_allowed`（[user_mgr.rs:176-224](../src/frame/control_panel/src/user_mgr.rs#L176-L224)）：
  - 必须是 Control Panel 会话；改自己要 sudo；Admin 改别人也要 sudo。
  - **没有保护 owner 账号**：任何持 sudo 的 Admin 都能改 owner 的密码。
- **sudo**：`sudo_by_password` 用 `validate_password_login` 重新验密码，签发带 sudo 标记的会话 token，默认 3 分钟（[verify_hub main.rs:1735-1777](../src/kernel/verify_hub/src/main.rs#L1735-L1777)）。Desktop 的改密码对话框就是先 sudo、再拿这个 token 调 `user.change_password`（[SecuritySection.tsx:60-122](../src/frame/desktop/src/app/users-agents/components/sections/SecuritySection.tsx#L60-L122)，最少 8 位）。
- **owner 签名登录已经存在**：`login_by_jwt`（[verify_hub main.rs:1414-1549](../src/kernel/verify_hub/src/main.rs#L1414-L1549)）。
  - `iss = "root"` 时用 ZoneDocument 的 owner key 验签（[main.rs:649-663](../src/kernel/verify_hub/src/main.rs#L649-L663)）。
  - 要求 `sub`、`appid`、`jti`；`jti` 放在内存里防重放。
  - 得到的是**普通会话，不是 sudo**，所以过不了 `user.change_password`。
  - 设计文档早就写了“持有 Root Key 即天然 sudo”（[10_user_lifecycle_and_permissions.md:95](../design/arch/10_user_lifecycle_and_permissions.md)），代码没实现。
- **Desktop 其他相关现状**：
  - 管理员替别人设密码：没有 Desktop 界面（后端支持）。
  - DID 登录（`DidLoginForm`）是跨 Zone 联邦登录，在自己的 Zone 上帮不了忘记密码的人。
- **发布测试**：SYS-07.1 / SYS-07.2 已写好，等产品定稿（[cases/sys.md:247-278](../test/release_test_plan/cases/sys.md)、[sys.spec.ts:339-352](../test/release_test_plan/e2e/specs/sys.spec.ts#L339-L352)）。

## 3. 方案

**原则：owner 私钥最大。** 有助记词（或已导入助记词、记得钱包密码的钱包），就能重设钱包、SN、自己是 owner 的每个 Zone 的密码。重设都靠短时（不超过 5 分钟）、绑定具体操作和对象、一次性的 owner 签名，不需要旧密码。

**钱包仍是“统一密码”**：重设后，SN 密码和 Zone 的 owner 密码都等于当前钱包密码（Q2）。这样钱包保存的 `wallet:` 凭证直接可用，用户只需要记一个密码。

各场景的路径：

| 场景 | 用户怎么做 | 背后发生什么 |
| --- | --- | --- |
| A. 记得钱包密码，忘了某个 Zone 的密码（包括导入后旧 Zone 拒绝新凭证） | 钱包 → 设置 → Zone → 这个 Zone →「重设密码」，或在登录失败的 `SignInDialog` 里点“忘记密码？” | 输入钱包密码 → 用 owner 私钥签 sudo 声明 → verify-hub `sudo_by_jwt` → `user.change_password`（新值 = 钱包密码的摘要）→ 用钱包凭证重新登录 |
| B. 忘了钱包密码 | 删除账号等要钱包密码的框里点“忘记密码？” → 用助记词重新导入这个身份，设新密码（Q1） | 导入覆盖本机同一身份的加密种子；其余身份数据保留。导入不联系 SN（Q3：导入时不一定联网）。之后按 A 重设各个 Zone；SN 密码在下一次用钱包激活时跟上（C） |
| C. 用钱包激活新 Zone | 和现在一样 | 激活页先用 owner 签名登录 SN，同时把 SN 密码设成当前钱包密码；`admin_password_hash` 和 SN 密码因此一致 |
| D. 网页激活选“我已注册” | 用户名 + 助记词 + 密码（忘了可以填新的） | node_daemon 用助记词签 SN 登录声明，SN 校验后把密码设成填的这个（Q8） |
| E. Desktop 登录页 | 点“忘记密码？” | 就地展开说明：owner 用 BuckyOS App 重设；其他成员找管理员 |

本期不做：

- 按邮箱找回 SN 密码（SN-Auth.md 规划的另一条路）。
- 没有助记词时的恢复：做不到，界面上要说清楚。
- 无 SN / BNS 的 Zone（企业版）：钱包导入找不到身份。
- CLI 用 owner 私钥重设：同样能用 `sudo_by_jwt`，以后再说。

## 4. 任务

### 4.1 SN（cyfs-gateway / sn-business / websdk）

- [x] **S1 AuthDB 加“改密码凭证”**
  - `SnAuthDB` trait 加 `update_password_credential(username, password_hash, password_salt, password_algo)`，同时更新 `updated_at`。
  - 实现：SQLite（`sn_auth.rs`）；S2S 客户端（`s2s/sn_auth_db.rs` 新常量，并加进 `auth_db_method_invalidates_read_cache`）；sn-business 的 `auth_repository.rs`、`auth_contract.rs`、`rpc.rs`（只给 `SnApi` 角色）、`db/repository.rs`。
  - 契约版本 3 → 4。表结构不变，schema 版本不动（Q4 定为进程内 `jti` 缓存，不加表）。
- [x] **S2 SN 方法 `auth.owner_login`**（`/kapi/sn/auth`）
  - 参数：`{name, owner_authorization, pwd_hash?}`。
  - 校验：
    - 把 `verify_remove_bound_zone_authorization` 里与操作无关的部分（读 OwnerDocument、选 key、EdDSA、时间窗）抽成共用函数，两个方法都用。
    - claims 按 §5.1。
    - 防重放（Q4）：`jti` 记进进程内缓存，保留到 `exp` 为止，重复的拒绝。多副本 SN 下同一 `jti` 可能被另一副本再接受一次，这是已知、接受的缺口。
    - 账号必须是 Active；按用户名加锁。
  - 改密码：claims 带 `pwd_hash_sha256` 时，参数里必须有 `pwd_hash` 且摘要相符。然后用现有的 `hash_password` 生成新凭证，走 S1 写入，再 `revoke_user_sessions`。
    - 如果 `pwd_hash` 本来就和现有凭证相符，不写、不吊销。每次钱包激活都会带它，不能因此把用户的其他 SN 会话踢掉。
  - 返回和 `auth.login` 一样（access + refresh），并 `update_last_login`。
  - 错误：签名或 claims 不对，用一个新的错误码，不要复用 1005 `invalid_password`，激活页要能区分开。
- [x] **S3 客户端**：websdk [sn_client.ts](../../buckyos-websdk/src/sn_client.ts) 加 `ownerLogin`，并补上 claims 构造函数（参照 `buildOwnerRemoveBoundZoneClaims`）。Rust 的 `cyfs-gateway-api/src/sn_client.rs` 没有调用方就不加。
- [x] **S4 文档**：[SN-Auth.md](../../cyfs-gateway/doc/SN/SN-Auth.md) 补 owner 签名登录与改密码，写在“密码找回流程”和“传统账号安全”两节里，标明它和按邮箱找回是两条路；sn-business 的 `docs/modules/sn-auth-db.md` 第 165-173 行的“credential mutation API”改为已实现。
- [x] **S5 测试**：
  - cyfs-sn：过期、`exp - iat > 300`、错 `aud`、错 `operation`、别人的 key、`kid` 不匹配、`pwd_hash` 与摘要不符、非 Active 账号。
  - 成功路径：旧密码 `auth.login` 失败、新密码成功、其他 session 被吊销；密码没变时不吊销。
  - sn-business：repository 和契约测试。

### 4.2 Zone（buckyos）

- [x] **Z1 verify-hub `sudo_by_jwt {jwt, target, aud?, expires_in_secs?}`**
  - 照 `handle_sudo_by_password` 写，验证部分复用 `verify_trusted_jwt`：
    - 只接受 `TrustedIssuerKind::Root`（`iss = "root"`，即 ZoneDocument 的 owner key，见 Q5）。
    - `sub` 必须等于 `system/zone_owner_user_id`。
    - claims 按 §5.2：必须有 `jti / iat / exp`，`exp - iat <= 300`，`iat <= now + 30`；`purpose` 必须是 `"sudo"`，`zone` 必须是本 Zone 的 DID，`appid` 必须与 target 一致。
    - `jti` 用 `mark_used` 防重放（键名不要和 `login_by_jwt` 的 `assertion:` 混用）。
  - 签发：账号要 Active、不受限，签发的 sudo token 与 `sudo_by_password` 相同，`AuthMethod::Assertion`。
  - 接线：[verify_hub_client.rs](../src/kernel/buckyos-api/src/verify_hub_client.rs) 加请求类型、handler trait 方法、分发分支（`"sudo_by_password"` 在第 1029 行，照它加）和客户端函数，[verify_hub main.rs](../src/kernel/verify_hub/src/main.rs) 实现。
  - 反向检查：`login_by_jwt` 收到带 `purpose: "sudo"` 的声明时拒绝，免得同一份声明换出一个普通会话、延长它的用途。
- [x] **Z2 `user.change_password`**
  - 用测试确认 `sudo_by_jwt` 得到的 token 能过 `password_change_allowed` 的“改自己”分支。
  - 保护 owner（Q10）：目标是 `system/zone_owner_user_id` 时，只允许 owner 自己改；别的 Admin 即使有 sudo 也拒绝。Desktop 没有替 owner 改密码的入口，Z4 的界面对 owner 账号不显示“重设密码”。
- [x] **Z3 Desktop 登录页“忘记密码？”**
  - 点了在表单下就地展开说明，不弹角落 toast，不跳新页。草稿：
    - “这个 Zone 是你的：打开 BuckyOS App →「设置」→「Zone」→ 选这个 Zone →「重设密码」。App 会用你的身份签名，把这里的密码改成 App 的密码。”
    - “App 的密码也忘了：在 App 里用助记词重新导入身份、设新密码，再按上面做。还没把这个身份导入 App：先用助记词导入。”
    - “你是这个 Zone 的其他成员：请管理员为你重设密码。”
  - i18n 9 种语言：`sso.ts` 的 en / zh，以及 `locales/*.json`。
  - 加 `data-testid`；更新 SYS-07.1 脚本与 `cases/sys.md` 的 SYS-07.1 / 07.2（顺便修正第 259 行过时的 `LoginPage.tsx:436`，以及第 245 行“修改按钮没有 onClick”的过时描述）。
- [x] **Z4 管理员替别人重设密码**（Q7）：在 `LocalUserDetailPage` 加“重设密码”，复用 `ChangePasswordDialog` 的 sudo + `changeUserPassword({userId})`。
- [x] **Z5 node_active 钱包路径改用 owner 签名登录 SN**
  - `signWalletDocuments` 的第二批签名改成 `[zoneDocument, SN 登录声明]`，不增加弹框次数。
    - 声明按 §5.1，`pwd_hash_sha256` 取第一批返回的 `pwd_hash` 的摘要。
    - 签名数量检查改为 2。
  - `activateNode` 用这份声明调 `ownerLogin(name, authorization, pwd_hash)`，不再用密码 `auth.login`。
    - 声明只能用一次、5 分钟过期，而 `memo` 会跨 commit 重试复用：第一次成功后把 refresh token 记进 wizard 数据，重试先走 refresh；refresh 也失效就清掉 `memo` 重新签。
  - `authorizeWalletDomainSession`：把没人校验的 `domain_bind` payload 换成 SN 登录声明（不带 `pwd_hash_sha256`），用 `ownerLogin` 拿会话。域名步骤从此不依赖 SN 密码。
  - 钱包 bridge 不用改：它对激活页签任意 JSON。
- [x] **Z6 node_active 网页恢复路径**（Q8）
  - `restoreWebOwner` 的顺序改为：派生 material → 读 BNS 上的 OwnerDocument 并比对 key → 让 node_daemon 签 SN 登录声明（带新 `pwd_hash` 的摘要）→ `ownerLogin`。
  - `RestoreIdentity` 的密码说明改成“忘了可以设新的”，并和注册页一样要求输入两次。
- [x] **Z7 node_daemon `sign_sn_owner_login {mnemonic_words, name, pwd_hash}`**：照 `sign_web_active_documents` 写，claims 在服务端按 §5.1 构造，不接受调用方传入任意 claims；只在未激活时提供。
- [x] **Z8 文档与手册**
  - 在 `doc/zh_CN/`、`sdk/zh_CN/` 搜 `verify_hub`、`LoginPage`、`node_active` 的“对应实现”，更新受影响的中文稿：至少 `permission-and-privacy.md` 第 51 行的“最高权限操作由 owner 私钥签名”加上 `sudo_by_jwt`。
  - `design/arch/verify-hub/` 补 `sudo_by_jwt`。
  - 按 AGENTS.md 的联动表检查 `buckyos_admin` 手册（身份 / RBAC 一行），不受影响也要在提交说明里写明依据。

### 4.3 钱包（BuckyOSApp）

- [x] **W1 用助记词覆盖导入同一身份**（Q1）
  - `import_did` 遇到同一 owner DID 时，不再报 `IdentityExists`，改为替换该记录的 `seed`（用新密码重新加密）。
    - `id`、`nickname`、`wallets`、`owner_document`、`sn_status` 和这个账号的 Zone 列表都保留。
    - 然后 `remember_password` 和 `account_changed`。
  - 不同 DID 撞名仍报 `NicknameExists`。
  - `ImportDid` 在覆盖前说明一句：“这台设备上已经有这个身份，导入后它的密码换成新密码。”
- [x] **W2 各个密码框里的“忘记密码？”**
  - 首先是删除账号的对话框（Q1，owner 点名）：用户正是因为忘了密码才想删。在它的密码框下放“忘记密码？”，点开后就地说明，并给一个进入导入页的按钮。删除本身仍然要密码，不变。
  - 同样处理：切换身份、备份（查看助记词）、签名弹框（桌面 [prompt.rs](../../BuckyOSApp/src-tauri/src/content/prompt.rs)，手机 [views.rs](../../BuckyOSApp/src-tauri/src/content/mobile/views.rs)）、解绑 Zone。
  - 说明：“钱包密码只保存在这台设备上，没人能帮你找回。用助记词重新导入这个身份，可以设一个新密码，不用删除，也不用重装 App。没有助记词就无法恢复。”
- [x] **W3 owner Zone 的「重设密码」**
  - Rust 新命令 `zone_reset_owner_password(zone, password)`，放在 `src-tauri/src/zone/`：
    1. 用 `sign_json_with_active_did` 按 §5.2 签名，`kid` 取 `ownerAuthenticationKeyId`。
    2. 经 `api.rs` 的 kRPC 调 verify-hub `sudo_by_jwt`，target `{kind: "system", service_id: "control-panel"}`。
    3. 拿 sudo token 调 control-panel `user.change_password {new_password_hash: password_digest(Zone 用户名, 钱包密码)}`。
    4. 成功后用钱包凭证 `zone_login`。
  - 前端：[ZoneDetail.tsx](../../BuckyOSApp/src/pages/main/ZoneDetail.tsx) 的 owner Zone 加一行“重设密码”。会话是 `need_password` 时把它放在显眼处。
  - 失败要就地说明：
    - Zone 版本太旧（`sudo_by_jwt` 未知方法）→“这个 Zone 需要升级后才能用钱包重设密码”。
    - owner key 不符 → “这个 Zone 不属于当前身份”。
    - 钱包密码错。
- [x] **W4 `SignInDialog`**：owner Zone 登录失败时显示“忘记密码？用钱包重设”，直接走 W3。
- 导入时不同步 SN 密码（Q3）：导入时不一定联网，SN 密码只在下一次用钱包激活时（Z5）跟上。导入保持现在的样子，不联系 SN。
- [x] **W5 i18n**：9 种语言。
- [x] **W6 文档**：[当前需求文档.md](../../BuckyOSApp/doc/当前需求文档.md) 补导入覆盖、重设 Zone 密码、“忘记密码？”说明三节；`BuckyApi.md` 不变（bridge 没改）。

## 5. 签名格式（各处照用，不要各写一套）

### 5.1 SN 登录声明（`auth.owner_login`）

- header：`alg = EdDSA`，`kid` = OwnerDocument 里的认证 key id。
- claims：

| 字段 | 值 |
| --- | --- |
| `sub` | `did:bns:<name>` |
| `aud` | `"sn"` |
| `operation` | `"auth.owner_login"` |
| `name` | 规范化后的用户名 |
| `iat` / `exp` | 秒；`exp - iat <= 300` |
| `jti` | 随机 |
| `pwd_hash_sha256` | 可选：`pwd_hash` 字符串 UTF-8 字节的 SHA-256，小写 hex。有它才改密码 |

### 5.2 Zone sudo 声明（`sudo_by_jwt`）

- header：`alg = EdDSA`。
- claims：

| 字段 | 值 |
| --- | --- |
| `iss` | `"root"` |
| `sub` | Zone 的 owner 用户名（`system/zone_owner_user_id`） |
| `appid` | `"control-panel"` |
| `purpose` | `"sudo"` |
| `zone` | 本 Zone 的 DID，防止同一 owner 的别的 Zone 拿来重放 |
| `iat` / `exp` | 秒；`exp - iat <= 300` |
| `jti` | 随机 |

## 6. 验收

单元测试：S5；verify-hub `sudo_by_jwt` 的过期、重放、别的 Zone、非 owner、`purpose` 不对，以及 `login_by_jwt` 拒绝 sudo 声明；control-panel 用 `sudo_by_jwt` 的 token 能改 owner 密码；钱包 `import_did` 覆盖与撞名。

端到端 DV，在带 SN 的多 Zone 环境、桌面版钱包上跑：

1. 钱包创建账号（密码 p1），激活 Zone Z1。
2. 在钱包里点“忘记密码？”→ 用助记词覆盖导入，密码 p2。
3. Z1 自动登录失败 → Zone 详情「重设密码」→ 自动登录成功；Desktop 用 p2 登录成功，用 p1 失败。
4. 用钱包激活 Z2：不再报密码错。SN `auth.login` 用 p2 成功、用 p1 失败；中转区域设置成功；Z2 用 p2 登录。
5. 网页激活“我已注册”：用户名 + 助记词 + p3 → 激活成功，SN 密码变成 p3。
6. Desktop 登录页“忘记密码？”出现说明，SYS-07.1 脚本过；按说明人工走完 SYS-07.2。
7. 负例：
   - 另一个身份的钱包对 Z1 重设，被拒。
   - 过期或重放的声明被拒。
   - 0.7.0 的 Zone 提示需要升级。

手机钱包（iOS / Android）和 Windows / macOS 的弹框路径如实标成“未验”，除非真跑过。

## 7. 发布顺序与兼容

- **SN 先发**：cyfs-sn 和 sn-business 的 AuthDB 契约必须同时升到 4（严格同版，不支持混跑）。动线上 SN 前先问 owner。
- **然后 websdk，再 buckyos 和 BuckyOSApp**。node_active 不保留“SN 不支持时退回密码登录”的分支：SN 先发就用不上。
- **Zone 侧**：只加 kRPC 方法，不改落盘格式（`users/*/settings` 字段不变），不动 `readers.toml`。0.7.0 的 Zone 没有 `sudo_by_jwt`，钱包按 W3 提示升级。

## 8. owner 裁决（2026-12-09）

| # | 问题 | 建议 | owner 答复 |
| --- | --- | --- | --- |
| Q1 | 忘了钱包密码怎么办。你的原话是“提示重装 App → 导入助记词”。但重装在多数平台清不掉 `wallet.store`：macOS / Linux 卸载不删应用数据，Windows 卸载默认保留，Android 没关 `allowBackup`（重装可能把数据恢复回来）；只有 iOS 会清掉，而 iOS 钥匙串里的凭证还在。何况就算清掉了，现在导入同一身份也会被 `IdentityExists` 拒绝 | 不让用户重装：提示“用助记词重新导入”，W1 让导入覆盖本机同一身份（助记词本身就是证明）。删除仍然要密码 | 按你的建议，这个可以在删除账号的对话框里做引导 |
| Q2 | 重设后 SN 和 Zone 的密码是什么 | 等于当前钱包密码（统一密码，钱包保存的凭证直接可用）。另一种做法是让用户另输一个 Zone 密码，钱包按 Zone 分别保存 | 按你的建议 |
| Q3 | 导入后是否立刻同步 SN 密码（原 W5，已删除） | 是。失败不提示，激活时还会同步 | 导入的时候不一定联网了，我觉得还是激活的时候重置简单点。 |
| Q4 | SN 侧 owner 声明的防重放 | 5 分钟窗口 + 进程内 `jti` 缓存，和 verify-hub 一样。多副本 SN 下同一 `jti` 可能被另一副本再接受一次：改密码是幂等的，登录重放需要先截获 HTTPS 请求。要彻底防住就在 AuthDB 加持久 `jti` 表（schema 也要升） | 按你的建议 |
| Q5 | verify-hub 只认 `iss = "root"`（ZoneDocument 的 owner key），还是也认 `iss = <owner 用户名>`（`users/<owner>/doc` 的 key，通常是同一把） | 只认 `root` | 按你的建议 |
| Q6 | 重设后是否吊销该账号在 Zone 上已有的会话 | 本期不做（`user.change_password` 现在也不吊销）。SN 侧在密码真的变了时吊销（S2），与 SN-Auth.md 的要求一致 | 按你的建议 |
| Q7 | 非 owner 账号忘了密码。登录页只能说“找管理员”，而管理员现在没有替人设密码的界面 | 本期补上 Z4（后端已有，改动小） | 按你的建议 |
| Q8 | 网页激活的“我已注册”本期是否也改成助记词证明（Z6 / Z7） | 是，同一个 SN 方法 | 按你的建议 |
| Q9 | 登录页是否带一个打开 BuckyOS App 的深链接（`buckyos://`，现在只放行 `app.open`） | 先不做，文字说明 | 按你的建议 |
| Q10 | 其他 Admin 拿 sudo 就能改 owner 的密码（`user_mgr.rs` 没保护 owner 账号）。有了本 TODO，owner 能用钱包夺回，但按“用户密钥最大”，是否应禁止别人改 owner 的密码 | 禁止，在 Z2 加一条检查 | 按你的建议 |

## 9. 顺带发现，不在本 TODO

- verify-hub 密码登录的 nonce 窗口：`MAX_LOGIN_NONCE_AGE_SECONDS = 3600 * 8` 是秒，但比较的是毫秒差（[main.rs:39](../src/kernel/verify_hub/src/main.rs#L39)、[main.rs:1082-1090](../src/kernel/verify_hub/src/main.rs#L1082-L1090)），实际窗口约 ±28.8 秒，客户端时钟偏差超过半分钟就登不上。
- `login_by_jwt`：不限制 `exp` 的长度；`iss` 为 root 或用户时不要求 `iss == sub`；重放缓存只在内存里，重启后在 `exp` 之前可以重放。
- SN `auth.login` 和 sn-user-api 登录都没有失败次数限制。
- 密码长度不一致：网页激活没有最小长度，钱包最少 6 位，Desktop 改密码最少 8 位。用钱包密码重设 Zone 密码，可能得到一个 Desktop 自己不允许设的 6 位密码。
- BuckyOSApp 注册了 `generate_zone_boot_config_jwt`，前端没用；`doc/当前需求文档.md` §7.6、§8.3、§11 还写着已经不用的 `user.bind_owner_key` 流程。

## 10. 实施记录（2026-12-09，未提交）

§4 全部实施，五个仓库都没有提交。改动在 cyfs-gateway（cyfs-sn、`doc/SN/SN-Auth.md`）、sn-business（`sn_auth_db`、`docs/modules/sn-auth-db.md`）、buckyos-websdk（`src/sn_client.ts`、测试、重新构建的 `dist/`）、buckyos、BuckyOSApp。

### 10.1 和 §4 不一样的地方

- Z5：commit 重试要用的 SN refresh token 记在 `memo` 里，不在 wizard 数据里。
- W3：DV 发现新命令没进 Tauri 的 ACL，App 里调用报 `zone_reset_owner_password not allowed`。已在 `src-tauri/build.rs` 和 `capabilities/main.json` 补上。
- Z6 按 §4 的顺序做：SN 密码在“我已注册”那一步点“继续”时就改了（`restoreWebOwner` 立即调 `ownerLogin`），不等激活提交；之后放弃激活，SN 密码也不会恢复。
- Z8：`buckyos_admin` 的 `references/settings.md` 加了一条“密码”。另外还改了 `permission-and-privacy.md`、`sdk/zh_CN/runtime.md`、`design/arch/verify-hub/{verify-hub.md,混合SSO技术契约.md}` 和 `design/sdk/runtime-login.md`。
- 发布测试：SYS-07.1 脚本、`cases/sys.md` 的 SYS-07.1 和 07.2、README 的缺口表都已更新。

### 10.2 测试

| 范围 | 结果 |
| --- | --- |
| cyfs-sn | `cargo test -p cyfs-sn`：244 + 4 + 2 通过 |
| sn-auth-db（含 Postgres） | 71 通过。有一次 1 个失败，是测试用的 Postgres 不稳，重启后全过 |
| websdk | `jest tests/sn_client.test.ts`：27 通过 |
| buckyos | verify_hub 53、control_panel 300、node_daemon 323、buckyos-api 564，全部通过 |
| node_active | `node --test`：56 通过 |
| Desktop | `users-agents-mapping` 通过；Playwright `sso-login` 和 `self-security` 23 通过 |
| BuckyOSApp | `cargo test --lib`：183 通过；vitest：238 通过；Linux 和 Android debug 构建通过 |

### 10.3 DV

环境：PVE 上的 ssotest，SN 是 VM 300 的 web3_gateway，换成了本树构建。Zone 侧用 `/home/lzc/buckyosapp-dev/ood/` 的 OOD 容器，基线是 ver0，叠加本树的 node_daemon、verify_hub、control_panel、Desktop 和 node_active。钱包是 Linux 桌面版 App，在容器里跑，用 WebDriver 驱动。

- 协议 DV `test/owner_reset_dv/owner_reset_dv.mjs`，用 `BUCKYOS_TEST_DNS=<sn ip>` 跑：33 项通过 32 项。没过的一项是 alice 上建管理员，原因是 alice 的数据早于 ver0，control_panel 拒绝 `user.create`，与本次改动无关。这一项在 App 激活的新 Zone 上补验，12 项全过。
- 第 1–4 步全过：
  - 创建身份（p1），激活 Z1。
  - 删除对话框里点“忘记密码？”，覆盖导入（p2）：身份仍是一个，Zone 还在。
  - 登录失败后出现“用钱包重设”。钱包密码错时就地提示；用 p2 重设成功，Z1 用 p2 能登录、用 p1 不行。
  - 激活 Z2：第一次就成功。SN 上 p2 能登录、p1 被拒，吊销了 7 个会话。App 对 Z2 的会话可用。
- 第 5 步通过：Zone 和 SN 的密码都变成 p3，p2、p1 被拒。激活页最后一直停在“正在检查域名”：dev SN 不中转 `public.<zone>` 这类子域名，未改动的 bob 也一样。
- 第 6 步：
  - SYS-07.1 在真实 Zone 上通过。修了脚本自己的断言：`T()` 是整串匹配，不能拿来做 `toContainText`。
  - 管理员给成员重设密码：界面通过，新密码能登录、旧密码不行。
  - 另一个管理员打开所有者时没有“重设密码”，打开成员时有。
  - SYS-07.2 是人工用例，没有完整走一遍。
- 第 7 步：过期、重放、别的 Zone、错 `purpose`、非 owner 都在协议 DV 和单测里验过；0.7.0 的 Zone 报 `Unknown method`（bob）。“另一个身份的钱包重设被拒”和“提示 Zone 升级”只在协议和单测层验过，App 界面上没有走。

### 10.4 未验

- iOS（Swift 没有编译）。
- Android 弹框：APK 构建了，没有在模拟器里跑。
- Windows 和 macOS 钱包的签名弹框。
- 重设之后移动中转区域：dev SN 没有 sn-business 的 `/api/user/login`，报 Unavailable。
- sn-business 跑在真实 SN 上的情况。

### 10.5 顺带发现（不在本 TODO）

- SN BNS 代理读 OwnerDocument 时只认内联 JSON（`parse_inline_document`）。种子账号（如 alice）的 OwnerDocument 是 JWT 形式，`auth.owner_login` 和已有的 `remove_bound_zone` 都会报 `bns_write_failed SERIALIZATION_ERROR`。App 和网页注册的新账号是 JSON 形式，不受影响。
- App 第一次激活时出现过一次 “RPC call failed: Load failed”：页面在等 Zone 文档投影时，大约 7 秒后关掉了 `commit_active` 的连接。重试后成功，也不用重新签名。原因没查清。
- SN 对过期或 `aud` 不对的声明，报错文字是 “signature does not match”。这是沿用的共用校验函数；错误码已经是 1031，激活页能区分。
- Desktop 里，另一个管理员打开所有者时，仍然显示“删除”和可改的账号类型。这是本次之前就有的界面，服务端有没有保护没有核对。
- 发布测试的 `rt.signIn` 经 SN 中转登录 OOD 容器时，`sso_callback` 报 “canonical origin does not match pending login”，改走 HTTP 直连就正常；`lib/sys.ts` 的 `setAccountType` 改成管理员没有生效。两处都没有查。

