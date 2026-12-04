# 文档 Review 中发现、需要 owner 决定的问题

2026-12-04，`doc/`、`sdk/` 中文稿对照代码 Review（TODO `doc-restructure-todo.md` 的 T4.2）时各组攒下的问题。文章正文已经按**当前代码的实际行为**写，这里只列需要决定的事：疑似 bug、安全缺口、设计取舍、对外能不能写。每条附代码位置。没有修代码。

## AiWorkspace（aiworkspace、aiws-for-code-agents、app-aiws-extension）

- **(a) 本 Zone 上用户的 CLI 做不了 `library install`。**
  - 它只接受 `app:buckycli@<user>` 会话（`src/frame/aiworkspace/server/src/ext.rs` 里的 `is_cli` 约第 109 行、`direct_installer` 约第 133 行）。
  - CLI 密码登录的目标正是这个 app（`../buckyos-websdk/cli/core/auth.ts` 的 `appAuthTarget`，第 403 行）。但没有这个应用实例时，verify-hub 会以 `AppAccessDenied` 拒绝（`src/kernel/verify_hub/src/main.rs` 的 `resolve_user_auth_target`，第 1029–1058 行）。
  - `dev-environment.md` 推荐的控制面板 sudo 会话又会被 `session_not_allowed` 拒绝。要决定：是让 verify-hub 认这个 CLI 目标，还是放宽 `library install` 接受的会话。
- **(b) `pikg build` 和 `aiws build` 冲突。**
  - 对 aiws-controls 源码，`pikg build` 只校验摘要、不重算，也不接受 `aiws build` 写进同一目录的 `.aiws-build.json`（`../buckyos-websdk/src/aiws_ext.ts` 约第 779 行，`cli/modules/pikg.ts` 约第 1082–1111 行）。
  - 结果是 `app-types.md` 写的"init → build --watch → pikg build/pack"走不通。要决定：pikg 是否该重算摘要、忽略点文件。
- **(c) 带凭据刷新的数据源实际没有凭据。** `auth_mode: hosted` 的数据源，定时刷新会跳过；手动 `proc.start` 刷新却仍按不带凭据的 GET 取数，没有判断 `auth_mode`（`server/src/source.rs` 的 `refresh`/`fetch_raw`，第 114–178、325 行起，对照第 159、175 行的注释）。要决定：手动刷新是否应当拒绝或等待 Agent。

## 应用能用的系统能力（app-conversation-embed、app-notify）

- (a) **应用读不了自己发起的会话。** RBAC 的 `app` 角色没有 `obj://msg-center/owners/*` 的规则（`src/kernel/buckyos-api/src/rbac_config.rs`）。这和 websdk `src/app-frame.ts` 的注释以及设计文档说的相反。要决定：要不要让应用读它发起的会话。正文按现状写了“读不了”。
- (b) **`agentDid` 只校验 DID 格式。** 应用可以以用户的名义对任意 DID 发起对话、发消息（`src/frame/desktop/src/components/conversation/embed/ConversationEmbedApp.tsx` 的 `targetSchema` / `resolve`）。要决定：是否限定为用户自己的 Agent。
- (c) **应用对通知的权限是用户级的。**
  - 应用能列出、读取用户的全部通知，能 ack 或 dismiss 任何 notice（`src/frame/msg_center/src/notify.rs` 的 `NotifyCaller::may_read` / `may_act_for_user`）。
  - TaskMgr 接受该用户任何主体提交的 `input` 回答，所以一个应用能回答另一个应用或 Agent 的提问（`notify.rs` 的 `notify_task_grants` 加上 TaskMgr 的 `commit_result`）。
  - 要决定：是否收紧到只限自己发的。正文按现状写了，并提醒“不要在通知里放只该本应用看到的内容”。
- (d) **升级到去掉某个权限的版本会被拦下（bug）。** `src/frame/control_panel/src/app_install_planner.rs:84` 的 `inherited_permissions` 把新 AppDoc 已不声明的权限也带了过去，`validate_permission_selection` 随后报 VERIFICATION_FAILED / CONFIG_BLOCKED（`app_install_driver.rs:68`）。复现：0.1.0 声明通知，0.1.1 不声明，从 0.1.0 升级到 0.1.1。
- (e) **`object-id` 附件的 `innerPath` 被丢掉。** 在 `ConversationEmbedApp.tsx` 的 `enqueueSend`。正文写成了已知限制。
- (f) **`quiet` 的 notice 一直是 `open`。** 它的记录是已读的，但仍计入铃铛和 `notify.summary`。要决定：铃铛和 summary 是否应把 `quiet` 排除。
- (g) **刚装好的应用有一段 RBAC 空窗。** 调度器还没写入 `g, app:<id>, app` 之前，调用全部 NoPermission（`src/kernel/scheduler/src/system_config_agent.rs` 约 1810 行）。建议在 `app-static-web.md` 或 `runtime.md` 里提一句，或者让安装等策略生效后再返回。
- (h) **在应用域名登录不会登录 Zone 根域。** 嵌入的系统会话页因此先显示登录页。要决定：是否在这里做 SSO 衔接。

## 企业版与运维（sdk/enterprise）

1. **公开二进制渠道**：没有。安装器和安装包只在私有的 `pve-pack-system/installer/linux.sh` 和内网域名上（默认 `buckyos-installer.tbudr.top`），公开仓库只能从源码构建。要不要给出公开的下载和安装地址？
2. **离线激活的 HTTPS**：离线激活的 Zone 没有 443，事后也不能补托管或上传证书（`src/kernel/scheduler/src/system_config_agent.rs` 的 `build_domain_gateway_config`、`src/kernel/node_daemon/src/domain/runtime.rs` 的 `hosting()`/`update()`）。另外，Desktop 对这种 Zone 显示"这个 Zone 使用 SN 提供的域名"，这句是错的（`src/frame/desktop/src/i18n/zone-domain.ts:313`、`ZoneDomainSection.tsx:178`）。是否支持事后配置 HTTPS？
3. **源码安装路线**：`buckyos-install` 不跑 `preflight`、`migrate`、`record-install`（`../buckyos-devkit/src/install.py`）。不跑 `record-install` 时，显示的版本不会更新（`src/kernel/sys_config_service/src/install_info.rs`）。要不要让它自动执行？
4. **自建系统包**：`.deb` 没有 prerm/postrm，卸载后服务仍然启用，drop-in `buckyos.service.d/90-offline-install.conf`（由 `src/publish/deb_pkg/node_update.py` 创建）也留着；`.rpm` 会停用服务但留下单元文件（`src/publish/make_local_rpm.py:585-600`）；两种包都不带 `machine.json`/`product.json`。是否补齐？
5. **`buckyos system status`**：每个服务都是 `unknown`（`../buckyos-websdk/cli/modules/system.ts:27`）。要不要做成真实的健康状态？
6. **过时常量**：`VERIFY_HUB_SERVICE_PORT = 3210` 已过时，实际端口是 3300（`src/kernel/buckyos-api/src/verify_hub_client.rs:17`），正文写 3300。
7. **kevent 鉴权**：3181 和 3183 监听 0.0.0.0，不鉴权（`src/kernel/node_daemon/src/kevent_server.rs:105`、`src/kernel/kevent/src/native_server.rs`）。要不要收紧？
8. **3185 来源规则**：放行所有 `172.*` 来源，局域网里 172.16/12 段的主机也能连进来（`src/rootfs/etc/boot_gateway.yaml:120` 的 `node_executor_entry`）。
9. **普通应用的存储权限**：普通应用容器以读写方式拿到整个 `storage/`，包括 Agent 的 `storage/apps/*`（`src/kernel/node_daemon/src/app_loader.rs:2834` 的 `worker_storage_dir`）。
10. **`provision status` 误报**：在网页激活的节点上报 `invalid`（`../buckyos-websdk/src/provision_activate.ts:769`，OWNER_ZONE_MISMATCH）。是否应该识别非离线激活的节点？
11. **SN 邀请码来源**：激活页要求填邀请码（`src/kernel/node_active/res/zh.json`），但哪里都没写企业客户怎么拿到。对外怎么写？
12. **`backup.py` 没有安装**：`src/rootfs/etc/backup.py` 在 rootfs 里，但不在安装清单里（`src/bucky_project.yaml`）。保留还是删除？
13. **恢复时的网络一致性检查**：一端缺 `machine.json` 时会报 `environment_mismatch`（`src/kernel/node_updater/src/backup/inspect.rs`）。缺省是否应该按默认网络处理？

## kRPC、kevent/kmsg、权限、CYFS

1. **kevent / kmsg 没有鉴权，而且公网可达。** kevent 的 `/kapi/kevent/*` 在任何检查之前就被转发；kmsg 完全不鉴权，`other_*_can_*` 不生效；两者经 443 都能访问。要决定是否收紧。位置：`src/rootfs/etc/boot_gateway.yaml:240-241`、`:509-513`；`src/kernel/kmsg/src/`；`msg_queue.rs:80-83`。
2. **框架服务被分进 `kernel` 组。** 这让默认策略里范围更窄的 `frame` / `system` 规则形同虚设。要决定保留现状还是分组。位置：`src/kernel/scheduler/src/system_config_agent.rs:1810-1836`，对照 buckyos-base `rbac_config.rs` 的 DEFAULT_RBAC_POLICY。
3. **nfs-server 不按应用收窄权限。** 以应用为 target 的用户会话被当成 `Actor::User(sub)`，没有按应用限制。位置：`src/frame/nfs_server/src/auth.rs:91-97`。
4. **密码登录的 nonce 窗口疑似单位错误。** 当前时间乘了 1000 变成毫秒，却和按秒定义的 `MAX_LOGIN_NONCE_AGE_SECONDS`（8 小时）比较，实际窗口约 28.8 秒。位置：`verify_hub/src/main.rs:40`、`:1081-1089`。
5. **repo-service 的 `validate_receipt` 不验签。** 只检查字段是否齐全、内容名是否匹配。位置：`src/frame/repo_service/src/service.rs:1268-1333`。
6. **PathObject 的 `host` 没人填。** 默认验证器要求有 `host`，但 cyfs-dir server 和 NdnDirServer 的使用方都不设置，所以带签名的 R Link 目前过不了验证；协议文档和标准对象文档也都没写 `host`。要决定改代码还是改协议。位置：
   - cyfs-ndn `cyfs_ndn_client.rs:146-150`
   - cyfs-ndn `cyfs_ndn_dir_server.rs:106-110`、`:1228-1231`
   - cyfs-ndn `ndn-dir-serve.rs:131`
   - cyfs-gateway `cyfs_dir_server.rs:493-499`
7. **dispatch 没有处理者时的返回和协议不一致。** 协议建议用 `cyfs-dispatch-error: no-handler`，实现返回的是 `cyfs-dispatch-status: rejected`、原因 `no-handler`。要决定改代码还是改协议文本。
8. **HomeStation 仍接受旧的 `cyfs://` 条目写法**，和“默认不做兼容”的原则不符，优先级低。位置：homestation `protocol.rs:485`。
9. **`cyfproof` 的 `consumption.join` / `report` 有 kRPC 接口，但没有 UI 调用方。** 要决定补 UI 还是先不提。

**代码 bug（未修）：** cyfs-ndn `ndn-lib/src/cyfs_dispatch.rs:141` 比较的是 `ty == "pack"`，应为 `"cypack"`。

## 启动、网关、rtcp、协议层

1. 网关向 SN 上报自有证书之前，SN 会终止默认域名的 TLS，能看到明文。这能否接受？对外文档要不要这样写（现在已按现状写进正文）？位置：cyfs-gateway `src/web3-gateway/web3_gateway.yaml:247-272`、sn-business `src/apps/sn_gateway/sn_relay.yaml:215-278`。
2. 被动准入是 `known_owner` 加 `anonymous: reject`，而且不在线查文档，外 Zone 设备的文档 Zone 也不回答，所以跨 Zone 第一次 rtcp 来访必然被拒，退回 HTTPS。这是有意的吗？要不要预热，或者放宽到 cross_zone？位置：cyfs-gateway `rtcp/rtcp.rs:2468-2475`（测试在 13019-13110）、`src/kernel/sys_config_service/src/zone_did_resolver.rs:1122-1180`、`src/kernel/buckyos-api/src/cross_zone_client.rs:25,627-660`。
3. `did_ip_hints` 已经生成，但没有任何地方读取它。接上还是删掉？位置：`src/kernel/scheduler/src/zone_route_builder.rs:583-676`。
4. 网关在所有检查之前就把 `/kapi/kevent/*` 转给 kevent，kevent 的 HTTP 入口也不要求令牌。要不要收紧？位置：`src/rootfs/etc/boot_gateway.yaml`（`forward_to_kevent`）。
5. Zone 提供的 Agent 文档没有签名，导致 did:bns Zone 的 Agent DID 在别的 Zone 验证失败。是签名，还是发布到 BNS？位置：`src/kernel/sys_config_service/src/zone_did_resolver.rs:470`、buckyos-base `name-client/src/resolver/verify.rs:292`。
6. SN 在链上的 controller 策略是通配（`[""]` 加 PUBLISH_DOCUMENT），包括所有者文档，只靠 SN 应用层的检查保护。要不要在链上收窄？另外，用户撤销这份授权目前没有入口，BNS 网页管理界面是只读的。位置：cyfs-gateway `bns-client/src/sn_bns_controller.rs:594-606`、`apps/bns/src/BnsCore.sol:822-823`、`cyfs-sn/src/sn_bns_proxy.rs:824-880`、`apps/bns-webui/src/main.tsx:7-9,42-48`。
7. BNS 部署在哪条链，能否对外写？正文已删掉链名。位置：`bns-webui/src/main.tsx:22-23`（chainId 10）、`apps/bns/hardhat.config.ts:60`。
8. `do_boot_upgreade` 是空的 TODO，正文标为规划。位置：`src/kernel/node_daemon/src/node_daemon.rs:586`。
9. 网页激活加自有域名得到的就是 did:bns 所有者加 did:web Zone，但 `buckyos provision status` 把这种组合报成 invalid（`OWNER_ZONE_MISMATCH`）。这个检查是只针对离线激活的布局吗？位置：buckyos-websdk `cli/modules/provision.ts`。
10. `buckyos obj read` 读取 DID Object 的 Card 和 Profile 时不验签。要不要补上？位置：buckyos-websdk `cli/modules/obj.ts:107-160`。

## 概述与内核（overview、kernel-*、flow-scheduler-loop、frame-services）

1. **System services effectively hold kernel rights.** Every `services/*` service gets `kernel`, which can read and write `security/*`. The default `frame`/`system` groups have no effect, and `workflow` is missing from the default groups. Decide whether the scheduler should write `frame`/`system` per service. `scheduler/src/system_config_agent.rs:150, :1830-1835`; `buckyos-api/src/rbac_config.rs:135, :321-341`.
2. **kevent and kmsg authentication.** kevent's HTTP entry needs no token, and kmsg does not check the caller (`QueueConfig.other_*_can_*` is not enforced). Decide whether to tighten. `node_daemon/src/kevent_server.rs`, `kmsg/src/sled_msg_queue.rs`.
3. **Multi-OOD.** system-config is not replicated. The first OOD waits forever for every OOD's `devices/*/info` before the boot schedule (no timeout). Decide whether to declare this path unsupported. `node_daemon.rs:931-955`.
4. **Worker containers mount too much.** Script apps in Worker containers get the whole `$BUCKYOS_ROOT/storage` (all NamedStore shards and every Agent's private storage) read-write, and `etc/` read-only. Decide whether to narrow it. `node_daemon/src/app_loader.rs:2834, :2914, :4733`.
5. **One unplaceable spec aborts the whole round,** including RBAC, gateway and service info. Model apps already skip only themselves. Decide whether to skip just that spec. `scheduler.rs:1359 → :899`.
6. **Change detection compares volatile fields** (memory usage, report times). RBAC and every gateway config are regenerated about every 30 s, and the snapshot is written in almost every round (3051 of 3064 rounds on the dev Zone). Decide whether to compare only stable fields. `system_config_agent.rs:3405`, `scheduler.rs:770, :787`.
7. **Rounds in the same process run independently,** with no lock and no conditional commit; on a score tie in a multi-node Zone the same app could be placed twice. Decide whether to serialise them. `system_config_agent.rs:3240, :3528`.
8. **A failed snapshot write stops the background loop** while the process stays up; and startup recovery runs before the RPC server and loop, so if its round never succeeds neither starts. `system_config_agent.rs:3549-3557`, `scheduler/src/main.rs:309-322`.
9. **Node status writes would break node config.** `ChangeNodeStatus` writes Prepare/Deleted into node config `state`, an enum that lacks those values. Not triggered today, but if it fires every later round fails. Decide how the node lifecycle should be wired. `scheduler.rs:837-856`, `buckyos-api/src/control_panel.rs:396-407`.
10. **System-service `UpdateInstance` is `unimplemented!()`.** It is unreachable today and would panic if reached. `scheduler/src/service.rs:42-43`.
11. **Most app permission scopes are not enforced.** 13 of the scopes in `permission.rs` (`kapi/*`, `wan`, `lan`, `zone/*`, and others) have no check anywhere. Implement, mark as planned, or delete? `buckyos-api/src/permission.rs:6-26`.
12. **No entry point for short hostnames.** `mutate_shortcut` has no caller, and the AppDoc's `default/app/<名字>` is never read. `scheduler_server.rs:91`, `install_plan_executor.rs:1220`.
13. **Kernel code depends on frame code.** `node_executor` depends on `agent_tool`/`llm_context`/`libopendan`; `node_updater` depends on several frame crates and pulls in smb code via `#[path]` (`node_updater/src/readers/config.rs:7`); `slog_daemon` depends on `slog_server`. Accept these exceptions, or move the shared code down?
14. **Dead or unused service entries.** `smb-service` is built and installed but never registered or run (`bucky_project.yaml:33, :123`; `scheduler/src/main.rs:118-154`). `system:slog-server` and `system:opendan` are dead RBAC entries (`rbac_config.rs:336-337`).
15. **Objects can strand on non-nfs-server nodes.** On a node without nfs-server, objects a `KernelService` writes to the local NamedStore cannot be bound into buckets, and nothing garbage-collects that node. `runtime.rs:356-365`; cyfs-ndn `bucket_store/src/store.rs:433-442`.
16. **Code bugs (report only, not fixed):**
    - `VERIFY_HUB_SERVICE_PORT = 3210` is unused and the real port is 3300 (`buckyos-api/src/verify_hub_client.rs:17`).
    - `buckyos app status <name without a dot>` treats the name as `did:bns:<name>` and fails with APP_NOT_INSTALLED, although the help text says "Installed App name or DID" (`buckyos-websdk/cli/modules/app.ts:2041`).
    - nfs-server's module comment still says `install_config.buckets` (`nfs_server/src/bucket/spec.rs:1-3`).

## AI OS、Agent 与 xllm

1. **`pikg doctor` exit code.** It exits 0 when `healthy` is false (websdk `cli/modules/pikg.ts:608-609`). Should it return non-zero?
2. **Default runtime for a skill install plan.** The Rust code uses the Agent's default runtime (`src/frame/opendan/src/home.rs:556-563`). The CLI help for `install`, `status` and `import` says "default: the private runtime" (websdk `cli/modules/skill.ts:141` and the import option). Which is intended? The docs follow the Rust code.
3. **Skill packages on the local shelf.** `buckyos app publish` accepts a skill package, but nothing installs one from the shelf: `skill install` rejects DID sources (`skill.ts:647-652`). Should this be supported, or should publish refuse skill packages?
4. **AICC Credit overdraft.** The check only refuses when `balance <= 0` (`src/frame/aicc/src/service/policy.rs:570-588`), so one large call can drive the balance well negative (`aicc_quota.rs:6-8`). Is that intended?
5. **Agents and event subscription.** `agent-did-object-lib` has `subscribe_event` (`runtime.rs:267`), but Agents only get `read`/`xcall` (`src/frame/agent_tool_cli_dev/src/lib.rs:45-60`). Should Agents be able to subscribe?
6. **No per-Agent limit on concurrent sessions.** The Supervisor puts no limit on how many sessions one Agent advances at once. `max_child_concurrency` only applies on the in-process `xagent run` path (`src/frame/lib_opendan/src/host/mod.rs:304`). Only the Todo dispatch limit of 4 exists (`src/frame/opendan/src/loader.rs:309-316`). Is a cap needed?
7. **Node session token on disk.** On node runtimes, a 24-hour, session-scoped token is written in plain form to `.opendan/session.token` in the working directory (`src/frame/lib_opendan/src/session_context.rs:20-32`). Is that acceptable, or should it be noted as a risk?

## 系统服务与 App 类型（system-services、app-types、app-script-host、app-self-host-group、typescript-first、app-layer）

**本组发现的：**
1. 省略端点的默认字段会让安装失败。打包工具允许省略 `scope`、`allow_guest`、`required`，但服务端按 Rust 结构补出这些字段后重算 AppDoc 对象 ID，结果对不上，在 `appdoc_binding` 失败。design/sdk/app-package-config.md 还写着“可省略”。要决定是规范化还是要求写全。位置：`src/kernel/buckyos-api/src/app_doc.rs:122-136`（serde default，没有 skip_serializing），`src/frame/control_panel/src/app_install_driver.rs:1190-1200`。
2. SDK 的 AppService 初始化无法直接使用。`initBuckyOS` 把 BUCKYOS_APP_TOKEN（登录断言）当会话令牌校验，报 app_instance_id mismatch，`login()` 根本走不到换令牌那一步。位置：buckyos-websdk `src/runtime.ts:400-404`（initialize → ensureAppServiceSessionToken）、`~869`（validateSessionToken）。
3. 新装的应用没有 settings 键，`getAppSetting`/`setAppSetting` 直接抛 key not found（sys_test 自己绕过了）。要决定是安装时建空设置，还是 SDK 把缺失当作 `{}`。位置：websdk `src/sdk_core.ts:604-627`、`src/runtime.ts:696`。
4. 应用容器端口映射在宿主所有地址上（`-p <实例端口>:<inner_port>`），局域网设备可以绕过网关登录直接访问应用。位置：`src/kernel/node_daemon/src/app_loader.rs:2125-2143`。
5. 非 Agent 的应用容器以读写方式挂入整个 `$BUCKYOS_ROOT/storage`。位置：`app_loader.rs:2834-2841`（worker_storage_dir）。
6. 拿不到 `buckycli@<用户>` 命令行会话：verify-hub 对这个目标做应用可用性检查，而 buckycli 不是已安装的应用，所以报 AppAccessDenied。结果是 `--policy local-developer`、`aiws library install`、“管理员命令行算 sudo”都用不了。另外，非命令行会话传 `--policy` 会被静默忽略。位置：`src/kernel/verify_hub/src/main.rs:1029-1060,1685`；`src/frame/control_panel/src/app_install_frontdoor.rs:36,537-555`；websdk `cli/core/auth.ts:80,394-407`。
7. `pikg init --kind script` 生成的 service_config_tips 是空的，不带 www 端点。位置：websdk `cli/modules/pikg.ts:742`。
8. 容器模式的语言判断不看入口扩展名。`buckyos_script.json` 指向 `server.ts` 而包里没有 deno.json 时启动失败；包里同时有 requirements.txt 时，TS 入口会被当成 Python 运行。原生模式则按扩展名判断，两种模式不一致。位置：`publish/aios/entrypoint.sh` 的 script_detect_language 和 run_script_app；`src/kernel/buckyos-api/src/product.rs:647-676`。
9. `buckyos log` 读不到 `logs/apps/<实例键>/` 下的应用日志。位置：control_panel `sys_log_mgr.rs` 约 478 行（只列顶层文件）。
10. `uninstall --data delete` 留下 system-config 里的 settings、spec 等键和节点包库里的包。要决定 settings 该不该删。位置：scheduler 的卸载流程；app-layer.md 的数据一节没有提到这一点。
11. 静态网页应用卸载后重装，网关仍提供旧文件：同名包在节点包库里有更高版本时，friendly link 不更新。位置：cyfs-ndn `src/package-lib/src/env.rs`（is_latest_version 约 913 行，update_friendly_path 约 995 行）；`src/kernel/node_daemon/src/node_daemon.rs:335-475`。

**system-services 的 fork 发现的：**
1. smb-service 从不被调度。位置：bucky_project.yaml:33,122；rbac_config.rs:338；node_updater readers/config.rs:150；scheduler main.rs:494。
2. repo-service 不读 settings 和 pkg_list。位置：system_config_builder.rs:518-547。
3. `/kapi/repo` 和 `/kapi/message-hub` 访问不到。位置：repo_service service.rs:903；control_panel main.rs:1549。
4. VERIFY_HUB_SERVICE_PORT 3210 没有用到。位置：verify_hub_client.rs:17 对比 verify_hub main.rs:93。
5. RBAC 基础分组和调度器把服务全归 kernel 不一致。位置：rbac_config.rs:321-342 对比 system_config_agent.rs:1830-1834。
6. workflow 的定义和 Run 事件只在内存里。位置：workflow state.rs:190-199,423-425。
7. workflow_service.rs:21,25 的注释说是 bucket ID。
8. Agent 的 app_info 键永远匹配不上。位置：system_config_agent.rs:1426-1431 对比 boot_gateway.yaml:280-306。
9. homestation 绑定 0.0.0.0。位置：homestation main.rs:246。
10. kmsg、kevent 没有鉴权，且监听 0.0.0.0。
11. system.status 的状态总是 "unknown"。位置：dashboard.rs:622。

**self-host-group 的 fork 发现的：**
1. allowed_clients 不列 control-panel 时，群主在 Desktop 里也无法打开和删除群。位置：group_types.rs check_client；group_service.rs group.delete。
2. Hook 的 HTTP 调用在写事务里进行，最长 30 秒。位置：group_service.rs 约 3753 行，group_store.rs begin。
3. 面板 sandbox 缺 allow-popups。位置：GroupExtensionPanels.tsx。
4. 放在应用子域名下的 Hook 入口必须 allow_guest。位置：boot_gateway.yaml check_oauth 约 402 行。

## 开发环境、Runtime、静态网页应用、移植已有应用

1. `config set --profile-name` 不会新建缺失的 profile 文件，会报 ENOENT（`buckyos-websdk/cli/modules/core.ts`）。
2. CLI 的密码登录和 `--policy local-developer` 都依赖 `app:buckycli@<user>` 会话，但 Zone 上没有安装这个应用，所以密码登录报 `AppAccessDenied`，`--policy` 对 sudo 令牌静默无效（`cli/core/auth.ts` 的 `LOGIN_APP_ID`；`control_panel/src/app_install_frontdoor.rs:36`）。
3. SDK 以 AppService 初始化后 `login()` 失败：`validateSessionToken` 把 `BUCKYOS_APP_TOKEN` 当会话令牌校验，没有像 Rust 那样先 `login_by_jwt`（`buckyos-websdk/src/runtime.ts:869-892`，`sdk_core.ts`）。
4. `setAppSetting` 在设置键还不存在时失败（`sdk_core.ts:604-627`）。
5. AppDoc 省略 `required`/`scope`/`allow_guest` 时，`pikg build` 能通过，安装却报 `appdoc_binding` 不匹配。Rust 端这些字段是 `#[serde(default)]` 且总会序列化出来，websdk 计算出的 ObjectId 和它不一致（`buckyos-api/src/app_doc.rs:122-136`，`control_panel/src/app_install_driver.rs:~1189`）。
6. `allow_guest:true` 时初始访问范围只写一条 `guest` 规则，Zone 里其他已登录用户会被拒，而 Desktop 可能把它显示成“所有人含访客”（`scheduler/src/install_plan_executor.rs:211-260`，`buckyos-api/src/app_availability.rs:474`，`desktop/.../availability.ts`）。
7. 静态网页应用没有 SPA 路由回退，dir server 的 `fallback_file` 没有用上；也没有官方方式声明“必须登录”，`app_install_deployer.rs:529` 只在没有 www 入口时补一个 `allow_guest:true` 的入口（`scheduler/src/system_config_agent.rs:829,1115`）。
8. 网关 `check_oauth` 的登录重定向总是 https，在 http 的开发 Zone 上会遇到证书警告（`src/rootfs/etc/boot_gateway.yaml`）。
9. `uninstall --data delete` 不删除 `users/<u>/apps/<AppId>/settings`（control_panel 的卸载流程）。
10. 网关把 `buckyos_refresh_token` Cookie 也转发给了应用后端（`boot_gateway.yaml`）。
11. 安装参数的 `data_mount_points.target_path`：开头的 `/` 被静默去掉；fetch 阶段不校验，`..` 要到容器启动时才报错；可以指向 `$BUCKYOS_ROOT` 下任何目录（etc、其他用户的 home），不检查归属（`node_daemon/src/app_loader.rs:4472-4498`，`app_install_deployer.rs` 的 `apply_selected_mounts`）。
12. Docker 容器端口绑定 `0.0.0.0`，局域网可以绕过网关直接访问（`app_loader.rs` 的 `-p` 参数）。
13. `expose.route` 为 `port`、`bash_envs`、`start_param` 都没有被使用（`scheduler/src/scheduler.rs:1310`，`app_loader.rs`）。文中仍保留规划标注。
14. CLI 自带的示例有误：`app reconfigure` 用内联 JSON 传 `--input`，实际不支持；`app rollback`/`uninstall` 用裸应用名，实际找不到（`cli/modules/app.ts:667` 及 help 示例）。
15. 每次安装都打印 `failed to release PIKG staging lease: staging handle expired`（install 流程）。
16. Rust 的 `get_data_folder()` 对应用服务返回 `$BUCKYOS_ROOT/data/<user>/<AppId>`，和 `BUCKYOS_DATA_DIR` 不一致（`buckyos-api/src/runtime.rs:2273`）。`buckyos-api` 也没有重新导出 `RPCErrors`，Rust 应用必须另外依赖 `kRPC`。
17. TS 的 `AppClient` 没有 Rust 那两个分支（走宿主网关、本机就是节点时走本机），即使在节点上也走公网域名（`buckyos-websdk/src/runtime.ts`）。需要决定是有意简化还是待补齐。
18. CLI 里 `BUCKYOS_APPCLIENT_SESSION_TOKEN` 的优先级高于显式传入的 `--session-token-file`（`cli/core/config.ts:248`，`auth.ts:165-193`）。
19. 构建脚本与配置：
    - `devenv.py:1113` 提示的 `--no-build-web-apps` 参数不存在，会被静默忽略；
    - `bucky_project.yaml:180` 的注释说会备份身份，代码里没有；
    - `check.py:16-18` 头注释过时；
    - `build-windows.yml:62` 和 devenv 在 Windows 上的 Python 回退都是 3.11，低于要求的 3.12；
    - `buckyos-install --all` 可能把 web3-gateway 装到 `/opt/web3-gateway`，在 root 属主的 `/opt` 上会失败（核对代理推断，未实测）。
20. BuckyOS Desktop 安装包的下载地址在仓库里找不到，正文只写了“发布页面”，需要 owner 给出链接。

- 命令行装 aiws 包（`aiws library install`）只认 CLI 自己的会话，而这个会话在 Zone 没装 `buckycli` 时拿不到。所以在开发 Zone 上，目前没有办法用命令行装 aiws 包。代码位置：`frame/aiworkspace/server/src/ext.rs:145`，以及 `verify_hub/src/main.rs:1029-1060` 的访问范围检查。

## 界面文案（翻译时发现）

- `src/frame/desktop/src/i18n/locales/fr.json`：`filebrowser.host.computer` 是 “ce ordinateur”，应为 “cet ordinateur”；`usersAgents.account.limitedHint` 里有 “l'disponibilité”；`homestation.prefs.muteTitle`、`homestation.menu.mutePerson` 的 “Ne montrer pas…” 不合法语语法；`homestation.audience.followers` 是 “Suiveurs”，其他地方用 “Abonnés”；`apps.agentGuide` 在法、德、西、日文里仍是 “Jarvis”，中英文已是 “My Agent”；`apps.systest` 是 “Système”；`app22.source.choose` 用 “package”，安装器其他文案用 “paquet”。
- 同一个 DNS 托管方式，激活页叫 “Managed by SN”，Desktop 叫 “Hosted by the SN”。
- 自备证书的报错，激活页和 Desktop 措辞不同（文章引用的是 Desktop 的）。
- BuckyOS Desktop 安装包的下载地址在仓库里找不到，`sdk/zh_CN/dev-environment.md` 只写了“从 BuckyOS 的发布页面下载”。
