# buckyos CLI 用户登录与短期授权实施 TODO（#813）

**已实施并提交（2026-12-16，buckyos-websdk `f119c0b`）。** 源码基线为 buckyos `aaa818c63`、buckyos-websdk `b217763`。Linux 和 Windows 真实 Zone 联调已过，结果、偏差和未验项见 [§7](#7-实施记录)。

背景见 [#813 原始报告](https://github.com/buckyos/buckyos/issues/813)、[改进方案](https://github.com/buckyos/buckyos/issues/813#issuecomment-7579723306)和 [Linux 实测](https://github.com/buckyos/buckyos/issues/813#issuecomment-7617581408)。当前 TS CLI 将用户密码和私钥登录都指向 `app:buckycli@<user>`，Verify Hub 按普通 App 查询安装记录。Linux 已用外部注入的 Control Panel sudo 会话完成一次默认策略安装，内置登录与提权流程仍需联调。

## 1. 实施目标

1. **高权限 token 短期有效，服务端禁止刷新。** 私钥 CLI 会话和密码临时 sudo 都遵守此约束。到期后，只有重新证明持有私钥或再次验证密码才能取得相应权限。原方案中“私钥登录得到的 buckycli 家族可以刷新”改为反向验收。
2. **在用户自己的开发机上签名。** Verify Hub 用 Zone 已登记的公钥验证登录断言。私钥留在开发机，远端只收到签名后的断言。使用已有身份目录和现有登录 RPC，用户无需把私钥放到公共开发服务器、OOD 或 CI。此次不引入配对、第二套开发密钥注册、助记词导入或新的密钥分发服务。
3. **身份和业务权限分别判定。** 登录保留真实主体。私钥证明身份，管理员资格由服务端按账号检查。只有安装等明确承认 CLI 的操作免去第二次确认，普通用户不会因此成为管理员。
4. **显式指定安装策略和 AIWS 用户直装只给管理员私钥会话。** 密码管理员加 sudo 可以完成普通安装，包括符合默认策略的本地包，以及通过系统安装器安装的 AIWS 包。保留现有 Agent 独立授权规则。

### 会话契约

| 凭证 | Verify Hub 方法和目标 | 签发结果 | 过期后的行为 |
| --- | --- | --- | --- |
| 用户本人私钥 | `login_by_jwt` → `system:buckycli` | User、`auth_method=assertion`、`sudo=false`，单个短期 session | 用原身份签新断言，重新登录 |
| 用户密码 | `login_by_password` → `system:control-panel` | User、`auth_method=password`、`sudo=false`，普通会话沿用原 token pair | 普通会话机制不变，刷新不能产生 sudo 或切换目标 |
| 密码二次确认 | `sudo_by_password` → `system:control-panel` | 同一用户的短期 `sudo=true` session，只有 `session_token` | CLI 用于本次重试后立即丢弃，后续提权重新验证密码 |
| OOD 设备私钥 | `login_by_jwt` → `system:buckycli` | Device，保留原有 token pair | 设备原有刷新流程不变 |
| 已注入的 token | 不重新交换 | 按原主体、目标、期限和权限使用 | 过期报 `SESSION_EXPIRED`，不自动换用户或请求提权 |

本轮建议私钥 CLI session 固定 **180 秒**，复用当前 `SUDO_SESSION_TOKEN_EXPIRE_SECONDS` 默认值，由服务端计算 `exp`。CLI 发起密码 sudo 时也请求 180 秒。保留其他调用方的 sudo 期限约定。一次重试是 CLI 的使用规则，服务端的短期 session 在到期前仍是 bearer token，不承诺单次消费或即时撤销。

## 2. Verify Hub 与共享协议

代码入口为 [Verify Hub](../src/kernel/verify_hub/src/main.rs)、[登录 RPC](../src/kernel/buckyos-api/src/verify_hub_client.rs)、[目标类型](../src/kernel/buckyos-api/src/app_identity.rs)和[会话校验](../src/kernel/buckyos-api/src/app_availability.rs)。

### V1　只开放用户私钥登录分支

- [x] 在 `handle_login_by_jwt` 完成验签、断言类型检查和主体分类后，针对 **User 且目标精确为 System{buckycli}** 单独判定。保留其他用户目标的 `resolve_user_auth_target` 和普通 App 的 availability 检查。设备即使目标相同也走原路径。
- [x] 复用 `verify_trusted_jwt` 和现有信任来源。普通登录要求 `TrustedIssuerKind::User` 且 `iss == sub == Zone 用户名`，用 `users/<user>/doc` 的默认公钥验签。核对公钥轮换时的缓存失效，重新认证要使用当前有效的登记公钥。不得使用请求附带的公钥建立信任。
- [x] owner 按本人账号登录时走同一条路径。对于 `iss=root` 的 Zone owner 签名，沿用 `handle_sudo_by_jwt` 的账号绑定，要求 `TrustedIssuerKind::Root` 且 `sub == zone_owner_user_id()`。拒绝 owner 代其他用户登录、`sub=root` 和 `purpose=sudo` 的声明。CLI 不自动改写 issuer 或轮换到 owner。
- [x] 复用 `active_account`、`reject_root_session_subject` 和 `SessionCeiling::for_user_type`。本轮仅允许本 Zone 活跃的非受限 User / Admin 登录该用户目标。账号已停用、受限、外部身份、无对应账号均拒绝。用户身份的校验失败直接返回，不降级成别的主体。
- [x] 保留验签算法、`exp`、`appid == target.appid_claim()`、禁止携带会话用途和目标类型等检查。要求非空 `jti`，忽略客户端声明的 sudo 权限。一次性断言用现有 `assertion:{iss}:{sub}:{jti}` 键，在签发前持同一把缓存锁完成判重和占用，避免并发二次签发。新登录生成新 session ID 和 token jti。重放缓存只覆盖本次进程生命周期。
- [x] 不向 `SYSTEM_LOGIN_TARGETS`、`SYSTEM_DELEGATION_TARGETS` 或系统内置 App 列表添加 buckycli。密码、两种 sudo、委托、邀请、App 登录、分享和跨 Zone 路径均不得签发用户 `system:buckycli`。不生成虚假的 App spec，不修改 RBAC 组。

### V2　单独签发，完全关闭刷新

- [x] 仅 V1 的成功分支构造 `SessionSubject` 和 `FamilyClaims::account(AuthMethod::Assertion, user_type)`。在进入 `issue_family` 前调用 `sign_session_token(&session, TokenUse::Session, &jti, now + 180, None, false)`。复用签名函数绑定主体、Zone、目标和期限。跳过 `fresh_stamp`、`sign_pair`、`FamilyStore::insert`，不生成 refresh JWT。仅缩短 family 的 `absolute_exp` 仍会允许期限内刷新，不满足要求。
- [x] 沿用 `login_by_jwt` 的 `TokenPair` 返回结构。Rust 和 TypeScript 现有 `refresh_token` 都是必填字符串，建议只在该新成功分支约定空串表示无刷新凭证。同步更新两端字段说明及序列化测试，其他成功分支仍返回有效的双 token。

  ```json
  {
    "session_token": "<Verify Hub 签发的短期 JWT>",
    "refresh_token": ""
  }
  ```

- [x] `handle_refresh_token` 继续拒绝空串、session 充当 refresh、无家族记录等情况。在 `recheck_family` 对 User + `system:buckycli` 的异常存量记录显式失效并清理，覆盖 Current 和 Grace 两种呈现，拒绝逻辑放在重新签发前。不要给 `recheck_principal` 增加 assertion 放行分支。设备同目标仍能正常刷新。
- [x] `handle_verify_token` 和业务服务仍可验证这张无家族的 session，过期即拒绝。验证两种高权 session 均不能作为 `delegate_user_session` 来源。CLI 退出时清空内存，无刷新凭证时不调依赖 refresh 的 `logout`。
- [x] 覆盖 `VerifyHubClient` 的 InProcess 和 kRPC 两种调用。CLI 直接读取 session。[Rust runtime](../src/kernel/buckyos-api/src/runtime.rs) 的 `validate_token_pair` 面向可续期的服务运行时，继续严格校验两张 JWT。单 token 结果不送入通用双 token 缓存。

## 3. Control Panel 与 AIWS

### A1　共用用户 CLI 会话判定

- [x] 在 `src/kernel/buckyos-api/src/` 复用 `AuthTarget`、`TokenPrincipalKind`、`AuthMethod` 定义纯判断。两个服务各自把**验签后**的主体映射成“本 Zone 非受限用户”、规范目标键、认证方式。三个条件须同时成立，缺字段时拒绝特权。服务端不信任命令名、来源标签或客户端自报的 CLI 标志。

  ```text
  用户 CLI = 本 Zone 非受限 User
          && canonical_key == "system:buckycli"
          && auth_method == Assertion
  管理员 CLI = 用户 CLI && 当前账号是 Zone 管理员
  ```

- [x] [Control Panel 认证](../src/frame/control_panel/src/sys_auth_backend.rs) 已解析 `principal_kind`、`authenticated_app_id`、`session.auth_method` 和 `is_restricted()`。替换 [安装入口](../src/frame/control_panel/src/app_install_frontdoor.rs) 的 `is_cli_user_session` 和 [owner.rs](../src/frame/control_panel/src/owner.rs) 的 `manager` 中旧 App 判断。保留 manager 原有控制面板用户分支和操作权限，不把管理员条件加给所有 owner 工具。
- [x] [AIWS 认证](../src/frame/aiworkspace/server/src/auth.rs) 已提供 `CallerClass::Account { restricted: false, .. }`、`caller.app_id` 和 `caller.auth_method`。用 `AuthMethod::parse` 归一化后替换 [ext.rs](../src/frame/aiworkspace/server/src/ext.rs) 的 `is_cli`。保留 `direct_installer` 的管理员复核、Agent 读写及风险控制。
- [x] 核对 [NFS bucket](../src/frame/nfs_server/src/bucket/mod.rs) 的 `session_of` / `caller_of`、[Task Manager](../src/kernel/task_manager/src/server.rs) 的 `zone_trusted` 与存储域、[Msg Center](../src/frame/msg_center/src/contact_rpc.rs) 的 `authorize_tag_change`。用户访问沿用同账号控制面板的用户语义，设备仍按设备处理。用实际 Zone 策略检查 bucket、NDM、system-config 的用户权限和显式 sudo 要求，不能仅凭 `system:` 前缀或 kernel 组判为系统服务。

### A2　分开检查默认安装与开发覆盖

| 操作 | 管理员密码普通会话 | 管理员 Control Panel sudo | 管理员私钥 CLI |
| --- | --- | --- | --- |
| 默认策略 fetch、重算、dry-run | 可预检，提示提交需 sudo | 可预检 | 可预检 |
| 符合默认策略的安装、升级、AIWS 系统安装 | 提交需 sudo | 允许 | 允许 |
| 用户显式传 `options.policy`，含 `--policy local-developer` | 拒绝 | 拒绝 | 允许合法调试策略 |
| 同版本不同内容覆盖 | 拒绝 | 拒绝 | 仅显式 `local-developer` 允许 |
| `aiws library install` 直接安装包文件 | 拒绝 | 拒绝 | 允许 |

- [x] `requested_policy` 无参数时继续由服务端选择。显式传值要求管理员 CLI，违规返回 `[install:policy_not_allowed]`，禁止静默丢弃。保留非法参数错误及 `SYSTEM_INTERNAL` 仅系统可用的规则。预检、重算和提交分别授权。在 [submit_app](../src/frame/control_panel/src/app_installer.rs) 的外部请求分支，显式策略判定放在 sudo 提示和幂等重放查找前，避免对无权操作索要密码。保留内部预装路径。
- [x] 保留 [install_policy_for](../src/kernel/buckyos-api/src/pikg_trust.rs) 的自动规则。未签名或自签本地包可被自动选为 `LocalDeveloper`，此时 `dev_install=false`。只有通过鉴权且显式要求 `LocalDeveloper` 才设置 `dev_install=true` 并允许 `allow_dev_overwrite`。保持信任、风险、指纹和版本检查。
- [x] 对齐 [#832](https://github.com/buckyos/buckyos/issues/832) 的预检呈现。让 `inspect_actor` / `inspect_summary` 保留不可提交的原因，在 `app_install.rs` 的 `PIKG_BLOCKER_*` 常量旁补 `session_not_allowed`。设备等会话返回该阻断原因，非管理员返回 `admin_required`。普通密码管理员只标 `actor.needs_password=true`，仍可生成计划。保留 Agent 的 `password_required` 交接语义。提交时仍由 `require_package_actor` 复核。

## 4. buckyos-websdk 与分发 CLI

以下路径相对 `buckyos-websdk/`。改源码后重建 SDK 和分发包，不手改 rootfs 中的副本。

### C1　开发机私钥与密码登录

- [x] `cli/core/auth.ts` 删除 `appAuthTarget` 及无用的 `createAppInstanceId` 引用。用户与设备私钥都传 `{kind:"system", service_id:"buckycli"}`。密码登录传 `{kind:"system", service_id:"control-panel"}`。保留 `src/verify-hub-client.ts` 的 `loginByJwt`、`loginByPassword` 请求结构及原有密码摘要流程。
- [x] 复用 `cli/core/identity.ts` 的 `resolveIdentityMaterial`、`scanIdentityCandidates` 和 `--identity <用户名或 DID>`。正式 Zone 使用 `~/.buckyos`，无须打开开发者模式。源码开发身份 `~/.buckycli` 仍受目标 Zone 的开发者模式控制。保留外部 token 优先级、OOD 自动身份和显式选择失败时的错误，不因业务权限不足自动换身份。

  ```text
  ~/.buckyos/local/identity/<DID.toFilename()>/did.json
  ~/.buckyos/security/<DID.toFilename()>/authentication.private.pem
  ```

- [x] 用户的 `did.json` 中 `id` 用于选择本地身份，`name` 对应 Zone 账号。缺失或不匹配时给出可诊断错误，不把裸 DID 送入现有 Agent issuer 分支。仅在本机读取 Ed25519 PKCS#8 私钥，用 `createLoginJwt` 生成 `iss=sub=用户名`、`appid=buckycli`、新 `jti` 和短期 `exp` 的断言。建议用户断言有效期 60 秒，保留设备原值。JWT 中的裸 `appid` 与服务端规范键 `system:buckycli` 要区分。
- [x] `AuthenticationSession.ensureValid()` 保留到期前 15 秒重新认证的机制。每次用已选私钥签新断言、调用 `loginByJwt`，服务端重新核验账号和签名。禁止拿旧 session 调 `refresh_token`。重签失败终止操作，不能静默改用设备或其他账号。普通命令和 REPL 均验证跨过期点的行为。
- [x] 在 `cli/core/runtime.ts` 的 `BuckyOSRuntimeAdapter.initialize` 显式传入登录使用的 `authTarget`，保持 `autoRenew:false`。检查 `src/runtime.ts` 的 `getAuthTarget()`，避免 AppClient 按 `ownerUserId` 又推导出 App 目标。外部注入的普通 App 会话保持原实例。
- [x] `cli/modules/auth.ts` 和 `AuthenticationSession.status()` 同步显示 `principal`、`principal_kind`、`appid`、`target_kind`、`auth_method`、`sudo`、`expires_at`，保留原 `authentication` 表示凭证来源。kRPC 省略为假的 `sudo` 字段，按 `claims.sudo === true` 展示。区分“可以用私钥重新登录”和“有 refresh 凭证”，不把现有 `renewable` 当成服务端可刷新标志。输出只用于诊断，禁止打印 token、断言、密码、摘要或私钥。

### C2　密码会话的单次 sudo

1. [x] 在 `cli/modules/app.ts` 的 `callControl` / `installRefusal` 处理安装错误。只对本次由密码登录的普通 Control Panel 用户，在可交互终端收到明确的 `[install:sudo_required]` 时提权。普通 TTY 命令和 `--cli` 都要支持。非交互、无 TTY 或外部凭证保留 `SUDO_REQUIRED`，`--yes` 只跳过操作确认。
2. [x] 在 `cli/core/auth.ts` 给认证接口添加本次 sudo 调用。隐藏输入同一用户的密码，使用独立的新 nonce、`setSeq` 和 `hashPassword`，调 `VerifyHubClient.sudoByPassword`，目标仍为 `control-panel`。不保存首次密码，不增加明文密码参数或环境变量。核对返回身份、目标、sudo 标记与期限，不符即中止。
3. [x] `cli/core/runtime.ts` 的客户端按服务缓存并从 `ensureValid()` 取 token。为本次重试提供不进缓存的独立 kRPC 客户端，保留同一 endpoint、方法、参数、trace、剩余超时和取消信号。只重试一次，成功或失败后均丢弃临时客户端。禁止覆盖 `#session` 或共享客户端，后续轮询、清理和下一条命令继续用普通会话。
4. [x] 对 `apps.submit` 重发相同的 Install 暂存句柄、`approved_plan_fingerprint` 和 `idempotency_key`，不重跑上传、预检和确认。[暂存绑定](../src/frame/control_panel/src/app_staging.rs) 要求用户、目标和 Zone 一致。`fetch` 的 Inspect 句柄在该命令结束时释放，不能拿来提交。[InstallPlan](../src/kernel/buckyos-api/src/app_install.rs) 不保存显式策略，`fetch` 与 `install` 各自从本次输入读取，提交时独立校验。
5. [x] `policy_not_allowed` 提示去掉 `--policy` 使用默认安装，或用管理员私钥登录。AIWS 用户直装受拒时提示走 `buckyos app install <包>`。同步 `--policy` 帮助和同版冲突提示。错误密码、二次拒绝、`password_required`、权限不足、过期计划、超时和取消都不触发再次提权或自动换身份。
6. [x] 在 `fetchApp`、`installApp` 的 dry-run 输出和 `confirmationSummary` 中保留 `summary.actor`、`blockers`。在 `assertNotBlocked` 显式识别 `session_not_allowed`，提示选择用户身份，不能建议设备会话重试 sudo。

## 5. 回归与验收

建议先写 V1 / V2 的拒绝和签发测试，服务端 A1 / A2 与客户端 C1 / C2 可按上表并行开发。两个仓库配套构建后跑真实 Zone。以下均已执行，结果见 §7。

### 自动化测试

| 位置 | 必须覆盖 |
| --- | --- |
| [verify_hub/src/test.rs](../src/kernel/verify_hub/src/test.rs) | 用 `test_hub()`、`MemoryDirectory` 建 active 普通用户、管理员和受限用户，给用户单独配置可信公钥。本人签名成功，owner 仅能登录本人。错密钥、账号不匹配、停用、受限、过期、错误目标、重复及并发使用同一断言拒绝。保留普通 App 缺安装记录的拒绝测试。 |
| Verify Hub 签发与刷新 | 检查 `exp` 在服务端签发时间加 180 秒的范围内、`sudo=false`、`refresh_token == ""`、`families().get(&session_key_of(...))` 为空。有效 session 可用，过期后拒绝。用空串、旧 session、构造的 Current / Grace 测试记录均不能刷新。用新断言登录得到新 session。设备同目标及普通控制面板的刷新、恢复窗口仍通过。 |
| Verify Hub 其他入口 | 密码、`sudo_by_password`、`sudo_by_jwt`、`delegate_user_session` 均不能取得用户 CLI 目标。错误密码拒绝。普通密码刷新后仍为原目标且无 sudo，短期 sudo 无刷新凭证。 |
| Control Panel | 在 `app_install_frontdoor.rs`、`sys_auth_backend_tests.rs`、`owner_access_tests.rs` 覆盖 A1 / A2 和旧 `app:buckycli@alice` 反例。修正 `app_installer_submit_action_tests.rs` 的 `device_principal()` 测试数据为 Device。验证 Agent 风险分级不变。 |
| AIWS | 更新 `server/tests/common/wishkit.rs`、`server/tests/ext.rs` 和 `src/frame/desktop/tests/aiworkspace/start-backend.mjs` 的 CLI 测试身份。管理员 assertion 直装成功，非管理员、Control Panel sudo、设备、缺失认证方式及旧 App 目标均失败。 |
| WebSDK | `tests/verify_hub_client.test.ts`、`cli/tests/auth_test.ts` 覆盖请求目标、空刷新字段、本机密钥选择、显式选择失败、到期重签和外部 token 过期。用可控时钟断言两次不同 jti 的登录和零次 refresh。 |
| CLI 提交 | `cli/tests/app_test.ts`、`cli/tests/runtime_test.ts` 覆盖一次上传、一次操作确认、两次同参数 submit、只创建一个任务。检查重试后普通 token 未变，错误或取消后无残留。覆盖非交互、设备、Agent、显式策略被拒、第二次拒绝、暂存过期及计划变更。 |

从 `buckyos/src/` 运行，先跑相关包。新增测试名称可按实现细分。

```sh
cargo test -p verify_hub -- --test-threads=1
cargo test -p buckyos-api -- --test-threads=1
cargo test -p control_panel -- --test-threads=1
cargo test -p aiworkspace --test ext -- --test-threads=1
```

从 `buckyos-websdk/` 运行。CLI 的 Deno 配置引用 `dist/node.mjs`，先构建以免测到旧 SDK。

```sh
pnpm run build
pnpm exec jest --runInBand tests/verify_hub_client.test.ts
pnpm run check:cli
pnpm run test:cli
```

### 正式分发 CLI 联调

用 `buckyos/src/` 下的 `uv run buckyos-build.py` 构建配套分发包，确认使用本次 WebSDK 源码。用已激活、没有 `users/<user>/apps/buckycli/spec` 的测试 Zone。Windows x86_64 和 Linux x86_64 各跑一轮。以下示例假定测试管理员为 `alice`，两个全新 App 的 ID 不同。远程开发机把回环地址换成测试 Zone 的 HTTPS 网关。

- [x] **密码路径。** 使用没有本地身份候选和注入 token 的独立测试账号环境，显式传 endpoint 排除 OOD 隐式设备身份。仅传 endpoint 仍会扫描用户目录。普通命令各自登录，dry-run 不提权，实际提交时额外提示一次 sudo。再用 `--cli` 验证后续命令不会继承 sudo。

  ```sh
  buckyos --endpoint http://127.0.0.1:3180 auth whoami
  buckyos --endpoint http://127.0.0.1:3180 app fetch ./ordinary.pikg --owner alice --plan ./ordinary.json
  buckyos --endpoint http://127.0.0.1:3180 app install ./ordinary.pikg --plan ./ordinary.json --dry-run
  buckyos --endpoint http://127.0.0.1:3180 app install ./ordinary.pikg --plan ./ordinary.json
  ```

- [x] **私钥路径。** 在个人开发机使用与 Zone 已登记公钥相符的测试身份，无外部 token 覆盖。关闭开发者模式验证 `~/.buckyos` 可用。确认 `whoami` 显示 user、buckycli、assertion，安装成功且无 sudo 密码提示。用单独的 AIWS 测试包验证用户直装。

  ```sh
  buckyos --endpoint http://127.0.0.1:3180 --identity alice auth whoami
  buckyos --endpoint http://127.0.0.1:3180 --identity alice app fetch ./dev.pikg --owner alice --policy local-developer --plan ./dev.json
  buckyos --endpoint http://127.0.0.1:3180 --identity alice app install ./dev.pikg --plan ./dev.json --policy local-developer
  buckyos --endpoint http://127.0.0.1:3180 --identity alice aiws library install ./controls.pikg
  ```

- [x] **交叉验证。** 密码管理员用默认策略安装本地包、通过 `app install` 安装 AIWS 包成功。普通和 sudo 会话显式传策略、直装 AIWS 均拒绝。用同版本异内容包做升级，不传首次安装计划，只有管理员私钥显式传 `--policy local-developer` 才能覆盖。换用户、目标或 Zone 不能沿用原暂存句柄。
- [x] **时限和身份。** 持续运行的 CLI 跨过 180 秒后能重新签名，单独持有旧 token 的客户端无法续期。用真实只读 RPC 验证新旧凭证结果，`whoami` 只解析本地声明。OOD 自动选择设备时显示 device，预检说明不能作为管理员提交，不提示 sudo。
- [x] **验收记录。** 记录两仓库提交、分发版本、平台、脱敏后的身份字段、服务端拒绝码、提交次数与任务最终状态。长耗时安装需验证已提交的任务能完成，轮询凭证到期不导致再次提交。不得记录真实凭证。

## 6. 文档和交付

- [x] buckyos 同步 `design/arch/verify-hub/verify-hub.md`、`doc/zh_CN/app-layer.md`、`sdk/zh_CN/dev-environment.md`、`sdk/zh_CN/app-script-host.md`、`sdk/zh_CN/app-aiws-extension.md` 和 `src/frame/aiworkspace/README.md`。写明个人开发机目录、文件访问权限、无私钥时的普通安装路径、短期凭证失效行为及设备身份限制。按仓库翻译流程生成译文。
- [x] WebSDK 同步 `doc/buckyos-tool的身份确定.md` 的 §2.3、§4–6、附录及伪代码，更新 `doc/modules/app.md` 和 CLI 帮助。删除旧 App 目标、客户端自签 `sudo:true` 和策略静默忽略的说明。
- [x] 在 `src/apps/jarvis_agent/agent/cmd_skills/` 核对 `buckyos_admin`、`buckyos_app_dev`、`buckyos_dev_release`、`aiworkspace_template_dev`。手册区分用户与 Agent，保留需要用户确认时的交接流程。
- [ ] 配套发布 Verify Hub、Control Panel、AIWS 和 TS CLI。无新增依赖、RPC 方法或持久化结构。旧版 App 目标不会获得 CLI 权限。确认真实联调结果后再更新 #813，设备预检结果另记到 #832。

## 7. 实施记录

### 联调（2026-12-16）

测试 Zone 是本机 PVE 上的 `charlie.me`（VM 303，SN 在 VM 300），换上本工作树构建的 verify_hub、control_panel、aiworkspace、task_manager 和 CLI 分发包（CLI 0.7.231，提交前的工作树）。Zone 里没有 `users/charlie/apps/buckycli/spec`。测完两台 VM 已回滚到联调前的快照。

| 场景 | 结果 |
| --- | --- |
| Linux，分发包（Deno），密码 | `whoami` 为 user / control-panel / password / sudo=false。预检 `needs_password=true`、无阻断，dry-run 不问第二次密码。安装 0.1.0、升级 0.2.0、`app install` 装 AIWS 包各只多问一次密码，任务成功 |
| 同上，拒绝 | 带 `--policy` → `POLICY_NOT_ALLOWED`，不问密码。同版本不同内容 → `VERSION_REJECTED`。`aiws library install` → `PERMISSION_DENIED`（`session_not_allowed`）。确认时密码输错或 Ctrl+C → 不重发 |
| 同上，`--cli` | 提权卸载后，下一条 `whoami` 仍是原会话、sudo=false，下一次卸载重新问密码。输出和用户目录里没有密码 |
| 外部注入的控制面板 sudo token | 带 `--policy`、`aiws library install` 都拒绝 |
| Linux，分发包，私钥 | `whoami` 为 user / buckycli / assertion。预检 `actor.kind=cli`。`--policy local-developer` 安装、同版本覆盖（`dev_overwrite`）、`aiws library install` 成功，从未问密码。同版本覆盖不带 `--policy` 被拒 |
| 私钥 `--cli` 停 190 秒 | 下一条命令自动重新登录，`expires_at` 更新 |
| 协议 | `refresh_token` 为空串，有效期 180 秒。重放、5 次并发只成功 1 次、别的密钥、`sub=root`、`iss=root` 代他人、`purpose=sudo` 均拒绝，`iss=root` 登录所有者本人成功。用空串或会话刷新被拒，密码和 `sudo_by_password` 换 `system:buckycli` 被拒 |
| OOD 上的设备身份 | `whoami` 为 device，预检 `blockers` 有 `session_not_allowed`，安装直接拒绝，不问密码 |
| 宿主机 npm 版 CLI（Node），远程，私钥 | 非交互安装要 `--yes`，成功。错密钥拒绝，不换身份 |
| Windows 10 x86_64（VM 113），分发包，远程 | 密码：安装只多问一次，`--policy` 被拒，`--cli` 提权卸载成功，密码不回显。私钥：`--policy` 安装、同版本覆盖成功，不问密码，`aiws library install` 因同一包已在库里返回 `satisfied` |

Windows 分发包是手工拼的：Linux 分发包的 CLI 目录，换上官方 `deno.exe` 2.9.8 和 `buckyos.cmd`，没有走 Windows 上的 `buckyos-build.py`。

### 自动化测试

| 范围 | 结果 |
| --- | --- |
| `cargo test`：verify_hub、control_panel、aiworkspace `--test ext`、msg_center、nfs_server、task_manager | 全部通过（62、322、16、298、296、45） |
| `cargo test -p buckyos-api --lib` | 550 通过、1 失败：`task_mgr::tests::download_notify_revision_is_the_latest_and_marked`，和本次改动无关 |
| websdk `check:cli`、`test:cli` | 269 通过、3 ignored |
| websdk 整套 jest | 1913 通过、1 失败：`file_meta.test.ts` 读本机样张目录，里面有一份 PDF，不是图片 |
| Desktop `pnpm run check` | 通过。Playwright 没跑 |

### 和方案不同的地方

1. 会话实际最晚在签发后 240 秒被拒绝。各服务验 token 都有 60 秒时钟宽限（验签库的默认值，对所有 token 一样），联调实测到期 55 秒仍接受、65 秒拒绝。没有改这个全系统的行为，已写进 `verify-hub.md`。一次性断言的占用也因此多留 60 秒。
2. `fetch` 和 dry-run 把 `actor`、`blockers` 放在一个 `preflight` 对象里，不放在顶层，否则表格输出会变成 “(empty)”。
3. 上传、暂存等长过程改成每个请求现取 token，因为 180 秒比一次大文件上传短。交给子进程（`obj call`）和流式连接（`executor`）的 token 不会更新，文档里写明了。
4. 修了 C2 依赖的两个已有问题：`--cli` 里输入的密码会明文回显并记成下一条命令（Node），或者根本读不到（Deno）；Node 版粘贴密码只读到第一个字符。新增 `cli/runtime/line_reader.ts`。

### 没有验到的

- 联调没有覆盖：非管理员用户、受限账号、Agent 安装、长耗时安装（Docker 镜像）期间会话到期、暂存句柄跨用户。这些只有单元测试。
- 没有专门核对过测试 Zone 的开发者模式开关，所以“关闭时 `~/.buckyos` 可用”只有单元测试。
- 正式 HTTPS 网关没有跑，联调都走 `http://…:3180`。
- 只有 `app` 命令会当场问密码。`ext-tools`、`agent`、`skill` 在密码会话里仍直接返回 `SUDO_REQUIRED`（方案只要求 `app.ts`）。
- `sdk/app-aiws-extension.md` 的英、法译文在这次之前就落后中文稿约 700 行，只更新了安装那两句，仍是 stale。
