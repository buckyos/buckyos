# 理解buckyos的身份体系

## 自验证流程

objid->namedobject , hash验证,objid里是内容相关的，和授权部分（签名段）无关
did->did_document ，授权验证（提供了可验证的身份体系）


## 常见的业务验证需要

一个业务在处理请求的时候，需要得到请求的下面关键要素
- action
- target resource path list
- operation userid
- operation appid

OOD/设备启动的时候，首先就是要知道自己所在的zone情况
    通过阅读设备配置文件，可以知晓：自己所在的zoneid,设备的owner,设备本身的did/device_info,设备自己的私钥

启动的时候，首先需要得到一个可信的ZoneConfig,然后根据这个ZoneConfig决定自己的下一步的动作
    得到可信zoneconfig的方法
        1. 验证zoneid->did_document(zoneconfig)，这个过程是did有限的
        2. 验证zoneconfig里的owner和设备的owner是相同的 （这意味着当zone的owner改变后，zone内的所有设备必须重新激活，防止zoneid配置被攻击后的潜在的隐私问题）。反过来，如果私钥丢失，只需要修改了zoneid的配置，那么所有的设备都会处于启动失败的状态。
        理解这个双向验证机制可以进一步理解系统对风险的管理。
        
        黑客攻击得到了owner密钥：用户用zone管理密钥（这甚至可以是传统的中心化身份）可以让zone不可用
        黑客攻击得到了zone管理密钥：不会修改

        


## sudo机制

SUDO 机制是由 Verify-Hub 提供的,通过一个特殊的提权对话框，要求管理员用户输入密码。在输入密码之后Verify-Hub  会签发一个 SUDO Session Token.

后续在发起请求时，就可以在请求中带上这个 Session Token。这就是 SUDO 的基本机制。Verify-Hub 的 Sudo 授权 token 通常都是时间比较短的（3分钟）,而且在 Sudo 的时候，可能会有明确的操作边界（填写aud)

sudo 的执行权限一样会受到 AppID 的限制。也就是说，其实对于非系统类的应用来讲，申请调用这个权限的意义不太大，因为它还是会被 AppID 限制住。

所以说，一般都是在类似于 Control Panel 这种系统 UI 中，即它的 AppID 本来就具有大权限的情况下，给 sudo 才有意义。

### sudo_by_jwt：所有者私钥换 sudo

Zone 所有者忘了口令时，钱包不靠口令拿 sudo（buckyos 仓库 `notepads/forgot-password-owner-key-reset-todo.md` Z1、§5.2）。

- 参数：`SudoByJwtRequest {jwt, target, aud?, expires_in_secs?}`（`deny_unknown_fields`）。不需要会话令牌。
- `jwt` 是 EdDSA 声明：`iss = "root"`（只认 ZoneDocument 的所有者 key，Q5）、`sub` = `system/zone_owner_user_id`、`appid` = `target` 的 appid（钱包用 `control-panel`）、`purpose = "sudo"`、`zone` = 本 Zone 的 DID、`iat` / `exp`（`exp - iat <= 300`，`iat` 最多超前 30 秒）、`jti`。
- 校验顺序：`verify_trusted_jwt` 验签（过期给 `owner_sudo_expired`，其它给 `owner_sudo_signature_invalid`）→ 签发者必须是 `root` → 字段（`owner_sudo_invalid`）→ `zone`（`owner_sudo_other_zone`）→ `sub` 必须是所有者（`owner_sudo_not_owner`）→ `jti` 没用过（键 `owner_sudo:<sub>:<jti>`，`owner_sudo_used`）→ 账号可用、不是受限账号。拒绝都是 `access_denied` / `credential_state`，原因在 `detail`。
- 通过后签发和 `sudo_by_password` 一样的 sudo 会话，`auth_method = assertion`；`jti` 记到 `exp + 30` 秒。
- `login_by_jwt` 拒绝 `purpose = "sudo"` 的声明（`login_assertion_is_sudo_statement`），这种声明不能当普通登录用。
- Control Panel 的 `user.change_password`：所有者账号的密码只有所有者自己能改（Q10），其它 Admin 带 sudo 也不行。



## 命令行登录（login_by_jwt → system:buckycli）

`buckyos` 命令行用私钥登录时，用户和设备都以 `{kind:"system", service_id:"buckycli"}` 为目标，但得到的会话不同：

| 主体 | 签发结果 | 过期后 |
| --- | --- | --- |
| 用户本人私钥 | 单个 180 秒 session，`principal_kind=user`、`auth_method=assertion`、`sudo=false`；`TokenPair.refresh_token` 是空串 | 签一份新声明重新登录 |
| OOD 设备私钥 | 设备的普通 token pair | 照常刷新 |

- 用户声明：`iss` 和 `sub` 都是 Zone 里的用户名，用 `users/<user>/doc` 当前登记的默认公钥验签（换钥后旧钥立即失效，不看缓存）。`iss=root` 只能登录 Zone 所有者自己的账号。要有非空 `jti`，同一份声明只能用一次，占用到 `exp` 加验签宽限的 60 秒；记录只在本次进程里。
- 只给本 Zone 活跃的非受限账号。停用、受限、外部身份、账号不匹配都拒绝，不降级成别的主体。声明里的 `sudo` 不起作用。
- 这张会话没有家族记录，所以不能刷新，也不能作为 `delegate_user_session` 的来源。库里万一有用户 `system:buckycli` 的记录，刷新时（包括宽限期）直接失效并清理。
- 只有 `login_by_jwt` 能签发它。密码、两种 sudo、委托、邀请、App 登录、分享和跨 Zone 都不能取得这个目标；`buckycli` 不是安装在用户名下的 App，Zone 里没有它的 spec。
- 服务认出“用户私钥命令行”要三个条件同时成立：本 Zone 非受限用户、目标 `system:buckycli`、`auth_method=assertion`（`buckyos-api` 的 `is_user_cli_session`）。它只说明是本人，管理员资格由各服务按账号再查。
- 命令行用密码登录时走 `login_by_password`，目标 `system:control-panel`，是普通的控制面板会话；要 sudo 的操作由命令行当场再问一次密码，用 `sudo_by_password` 换 180 秒的 sudo 会话，只发一次请求。
- 各服务验 session token 时都有 60 秒时钟宽限（验签库的默认值，对所有 token 一样），所以 180 秒的会话最晚在签发后 240 秒被拒绝。

## 会话持久化与混合 SSO 方法

- refresh family 存在本地 SQLite `data/var/verify-hub/sessions.db`（不存 token 明文，宽限答复按记录重签）；单实例，迁移或恢复后全部重新登录。
- 每对用户 token 带 `auth_method`（password / exclusive_invite / did_federation / assertion）与会话上限（`restricted` + `scopes`）；refresh、delegate 只收窄不放宽。
- 新方法：`login_by_exclusive_invite`、`revoke_families`、`issue_federation_code`、`login_by_remote_verify_hub`（这四个只接受 Control Panel 服务会话）与公开的 `exchange_federation_code`。wire 与流程见 [混合 SSO 技术契约](混合SSO技术契约.md) §5、§7、§9。
- Limited 账号不签发 sudo；`password_state=unset` 的账号在比较摘要前即拒绝密码登录。
- `sudo_by_jwt`：所有者私钥签的一次性声明换 sudo 会话，只给 `system/zone_owner_user_id`，见上文“sudo 机制”。
